"""A pretend router with UPnP, to try port forwarding on a computer that has none. Linux only, as root.

Give the computer a network at home and an address on the internet, both for itself alone:

    ip address add 192.168.77.2/24 dev eth0     # the hub
    ip address add 192.168.77.1/32 dev lo       # the router
    ip address add 203.0.113.5/32 dev lo        # what the internet sees

Then run this with what the router is like:

- `open`     does what the hub asks
- `refuses`  doesn't let the hub change anything
- `taken`    forwards port 443 to another device already
- `silent`   has no UPnP
- `shared`   gets an address from the provider that several homes share

It reads lines, for what somebody does in the settings of the router: `forward 192.168.77.2 7449` and `clear`.

Certificates come from Pebble, with 443 as its `tlsPort`. Start the test home with `--web-listen 0.0.0.0:7449`,
`--certificates-from https://localhost:14000/dir` and an `SSL_CERT_FILE` that has the certificates of Pebble in it. Whoever
connects to 203.0.113.5 from there (`curl --interface 203.0.113.5`) is a stranger on the internet.
"""

import re
import socket
import struct
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROUTER, PUBLIC, SHARED = "192.168.77.1", "203.0.113.5", "100.64.3.4"
PORT = 5055
SERVICE = "urn:schemas-upnp-org:service:WANIPConnection:1"
GATEWAY = "urn:schemas-upnp-org:device:InternetGatewayDevice:1"

kind = sys.argv[1] if len(sys.argv) > 1 else "open"
forwarded = {}


def pump(source, to):
    try:
        while data := source.recv(65536):
            to.sendall(data)
        to.shutdown(socket.SHUT_WR)
    except OSError:
        pass


def lead(visitor, who):
    to = forwarded.get(443)
    if to is None:
        visitor.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        return visitor.close()
    # Those from the internet keep their address. Whoever is at home already seems to come from the router.
    hub = socket.socket()
    hub.bind((PUBLIC if who == PUBLIC else ROUTER, 0))
    try:
        hub.connect(to)
    except OSError as error:
        print(f"nobody is at {to}: {error}", flush=True)
        return visitor.close()
    threading.Thread(target=pump, args=(visitor, hub), daemon=True).start()
    pump(hub, visitor)
    hub.close()
    visitor.close()


def let_visitors_in():
    door = socket.create_server((PUBLIC, 443), backlog=50)
    while True:
        visitor, (who, _) = door.accept()
        threading.Thread(target=lead, args=(visitor, who), daemon=True).start()


def device(name, inside):
    return f"<device><deviceType>urn:schemas-upnp-org:device:{name}:1</deviceType>{inside}</device>"


def devices(inside):
    return f"<deviceList>{inside}</deviceList>"


def action(name, *arguments):
    inside = "".join(
        f"<argument><name>{one}</name><direction>in</direction><relatedStateVariable>x</relatedStateVariable></argument>"
        for one in arguments
    )
    return f"<action><name>{name}</name><argumentList>{inside}</argumentList></action>"


OFFERS = (
    f"<serviceList><service><serviceType>{SERVICE}</serviceType><serviceId>urn:upnp-org:serviceId:WANIPConn1</serviceId>"
    "<controlURL>/control</controlURL><eventSubURL>/events</eventSubURL><SCPDURL>/actions.xml</SCPDURL></service></serviceList>"
)
ABOUT = '<root xmlns="urn:schemas-upnp-org:device-1-0">{}</root>'.format(
    device("InternetGatewayDevice", devices(device("WANDevice", devices(device("WANConnectionDevice", OFFERS)))))
)
WHICH = ("NewRemoteHost", "NewExternalPort", "NewProtocol")
WHERE = ("NewInternalPort", "NewInternalClient", "NewEnabled", "NewPortMappingDescription", "NewLeaseDuration")
ACTIONS = '<scpd xmlns="urn:schemas-upnp-org:service-1-0"><actionList>{}</actionList></scpd>'.format(
    action("AddPortMapping", *WHICH, *WHERE)
    + action("DeletePortMapping", *WHICH)
    + action("GetExternalIPAddress")
    + action("GetGenericPortMappingEntry", "NewPortMappingIndex")
)


class Settings(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def say(self, code, text):
        body = f'<?xml version="1.0"?>{text}'.encode()
        self.send_response(code)
        self.send_header("Content-Type", "text/xml")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def answer(self, code, text):
        soap = "http://schemas.xmlsoap.org/soap/envelope/"
        self.say(code, f'<s:Envelope xmlns:s="{soap}"><s:Body>{text}</s:Body></s:Envelope>')

    def refuse(self, code, why):
        error = (
            f'<UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>{code}</errorCode>'
            f"<errorDescription>{why}</errorDescription></UPnPError>"
        )
        fault = f"<faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail>{error}</detail>"
        self.answer(500, f"<s:Fault>{fault}</s:Fault>")

    def do_GET(self):
        self.say(200, ACTIONS if "actions" in self.path else ABOUT)

    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"])).decode()
        name = self.headers["SOAPAction"].split("#")[1].strip('"')
        asked = dict(re.findall(r"<(New\w+)>(.*?)</", body))
        print(name, asked, flush=True)
        told = ""
        match name:
            case "GetExternalIPAddress":
                told = f"<NewExternalIPAddress>{SHARED if kind == 'shared' else PUBLIC}</NewExternalIPAddress>"
            case "AddPortMapping" if kind == "refuses":
                return self.refuse(606, "Action not authorized")
            case "AddPortMapping" if kind == "taken":
                return self.refuse(718, "ConflictInMappingEntry")
            case "AddPortMapping":
                to = (asked["NewInternalClient"], int(asked["NewInternalPort"]))
                forwarded[int(asked["NewExternalPort"])] = to
            case "DeletePortMapping":
                forwarded.pop(int(asked["NewExternalPort"]), None)
            case "GetGenericPortMappingEntry" if int(asked["NewPortMappingIndex"]) < len(forwarded):
                port, (ip, to) = list(forwarded.items())[int(asked["NewPortMappingIndex"])]
                entry = {"RemoteHost": "", "ExternalPort": port, "Protocol": "TCP", "InternalPort": to, "InternalClient": ip}
                entry |= {"Enabled": 1, "PortMappingDescription": "", "LeaseDuration": 3600}
                told = "".join(f"<New{key}>{value}</New{key}>" for key, value in entry.items())
            case _:
                return self.refuse(713, "SpecifiedArrayIndexInvalid")
        self.answer(200, f'<u:{name}Response xmlns:u="{SERVICE}">{told}</u:{name}Response>')


def be_found():
    everybody = "239.255.255.250"
    listens = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    listens.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listens.bind((everybody, 1900))
    network = socket.inet_aton(everybody) + socket.inet_aton("192.168.77.2")
    listens.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, network)
    answers = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    answers.bind((ROUTER, 0))
    while True:
        question, who = listens.recvfrom(2048)
        if b"M-SEARCH" in question and b"InternetGatewayDevice" in question:
            place = f"http://{ROUTER}:{PORT}/about.xml"
            answers.sendto(f"HTTP/1.1 200 OK\r\nST: {GATEWAY}\r\nLOCATION: {place}\r\nUSN: uuid:1\r\n\r\n".encode(), who)


threading.Thread(target=let_visitors_in, daemon=True).start()
if kind != "silent":
    threading.Thread(target=be_found, daemon=True).start()
    threading.Thread(target=ThreadingHTTPServer((ROUTER, PORT), Settings).serve_forever, daemon=True).start()
for line in sys.stdin:
    match line.split():
        case ["forward", ip, port]:
            forwarded[443] = (ip, int(port))
        case ["clear"]:
            forwarded.clear()
    print(forwarded, flush=True)
