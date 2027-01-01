package main

import (
	"context"
	"crypto/tls"
	"net"
	"net/http"
	"net/http/httputil"
	"net/netip"
	"net/url"
	"time"

	"tailscale.com/client/local"
	"tailscale.com/ipn"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/tsnet"
)

const (
	// How often to look although Tailscale has not said that something changed.
	lookAgain = 30 * time.Second
	// Somebody may be in the middle of allowing something on the pages of Tailscale, which nobody tells us about.
	lookSoon = 3 * time.Second
	// Getting a certificate for a new address takes a while.
	patience = 3 * time.Minute
)

// What the hub gets to know.
type status struct {
	// `starting`, `sign_in`, `approve`, `allow`, `certificate`, `open` or `failed`.
	State string `json:"state"`
	// Where somebody has to do something at Tailscale.
	URL string `json:"url,omitempty"`
	// The address that leads here, such as `https://home.example.ts.net`.
	Address string `json:"address,omitempty"`
	// When somebody has to sign in to Tailscale again.
	Expires *time.Time `json:"expires,omitempty"`
	Error   string     `json:"error,omitempty"`
}

func (it status) is(other status) bool {
	isSameTime := it.Expires == other.Expires ||
		it.Expires != nil && other.Expires != nil && it.Expires.Equal(*other.Expires)
	it.Expires, other.Expires = nil, nil
	return isSameTime && it == other
}

type funnel struct {
	server *tsnet.Server
	hub    *url.URL
	say    func(status)
	// Only for tests, because nobody gives them a certificate.
	certificate func(*tls.ClientHelloInfo) (*tls.Certificate, error)

	tailscale *local.Client
	said      status
	// The address that `web` answers at.
	address  string
	web      *http.Server
	asked    bool
	waitsFor time.Duration
}

func (f *funnel) run(ctx context.Context) error {
	f.tell(status{State: "starting"})
	tailscale, err := f.server.LocalClient()
	if err != nil {
		return err
	}
	f.tailscale = tailscale
	defer f.close()
	changed := make(chan struct{}, 1)
	go f.listen(ctx, changed)
	for ctx.Err() == nil {
		f.waitsFor = lookAgain
		now, err := f.look(ctx)
		if err != nil && ctx.Err() == nil {
			now, f.waitsFor = status{State: "failed", Error: err.Error()}, lookAgain
		}
		if ctx.Err() == nil {
			f.tell(now)
		}
		select {
		case <-ctx.Done():
		case <-changed:
		case <-time.After(f.waitsFor):
		}
	}
	return nil
}

// Hears when something changes at Tailscale.
func (f *funnel) listen(ctx context.Context, changed chan<- struct{}) {
	for ctx.Err() == nil {
		if watcher, err := f.tailscale.WatchIPNBus(ctx, 0); err == nil {
			for {
				if _, err := watcher.Next(); err != nil {
					break
				}
				select {
				case changed <- struct{}{}:
				default:
				}
			}
			watcher.Close()
		}
		select {
		case <-ctx.Done():
		case <-time.After(time.Second):
		}
	}
}

func (f *funnel) tell(now status) {
	if !now.is(f.said) {
		f.said = now
		f.say(now)
	}
}

// Does the next step that is possible and says where that leads.
func (f *funnel) look(ctx context.Context) (status, error) {
	tailscale, err := f.tailscale.StatusWithoutPeers(ctx)
	if err != nil {
		return status{}, err
	}
	switch tailscale.BackendState {
	case ipn.NeedsLogin.String():
		f.close()
		f.waitsFor = lookSoon
		if tailscale.AuthURL != "" {
			return status{State: "sign_in", URL: tailscale.AuthURL}, nil
		}
		if !f.asked {
			f.asked = true
			return status{State: "starting"}, f.tailscale.StartLoginInteractive(ctx)
		}
		return status{State: "starting"}, nil
	case ipn.NeedsMachineAuth.String():
		f.close()
		return status{State: "approve", URL: "https://login.tailscale.com/admin/machines"}, nil
	case ipn.Running.String():
		f.asked = false
		return f.open(ctx, tailscale)
	}
	return status{State: "starting"}, nil
}

// This device is in the Tailscale network, so it can let the internet in if Tailscale allows that.
func (f *funnel) open(ctx context.Context, tailscale *ipnstate.Status) (status, error) {
	if ipn.CheckFunnelAccess(443, tailscale.Self) != nil || len(tailscale.CertDomains) == 0 {
		f.close()
		f.waitsFor = lookSoon
		allows, err := f.tailscale.QueryFeature(ctx, "funnel")
		if err != nil {
			return status{}, err
		}
		if allows.Complete || allows.URL == "" {
			// Tailscale tells every device in a moment.
			return status{State: "starting"}, nil
		}
		return status{State: "allow", URL: allows.URL}, nil
	}
	domain := tailscale.CertDomains[0]
	now := status{State: "open", Address: "https://" + domain, Expires: tailscale.Self.KeyExpiry}
	if f.address == now.Address {
		return now, nil
	}
	f.close()
	f.tell(status{State: "certificate", Address: now.Address})
	if f.certificate == nil {
		// Otherwise the first visitor would wait for it.
		ctx, cancel := context.WithTimeout(ctx, patience)
		defer cancel()
		if _, _, err := f.tailscale.CertPair(ctx, domain); err != nil {
			return status{}, err
		}
	}
	return now, f.serve(now.Address)
}

func (f *funnel) serve(address string) error {
	certificate := f.certificate
	if certificate == nil {
		certificate = f.tailscale.GetCertificate
	}
	encryption := &tls.Config{
		GetCertificate: certificate,
		MinVersion:     tls.VersionTLS12,
		NextProtos:     []string{"h2", "http/1.1"},
	}
	listener, err := f.server.ListenFunnel("tcp", ":443", tsnet.FunnelTLSConfig(encryption))
	if err != nil {
		return err
	}
	f.address = address
	f.web = &http.Server{
		Handler:           passOn(f.hub),
		ConnContext:       remember,
		ReadHeaderTimeout: 20 * time.Second,
		IdleTimeout:       2 * time.Minute,
	}
	go f.web.Serve(listener)
	return nil
}

func (f *funnel) close() {
	if f.web != nil {
		f.web.Close()
	}
	f.web, f.address = nil, ""
}

// Takes this device out of the Tailscale network.
func (f *funnel) forget() error {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	if f.tailscale == nil {
		return nil
	}
	return f.tailscale.Logout(ctx)
}

type visitor struct{}

// Notes who called. For what comes through Funnel, the other side of the connection is a computer of Tailscale.
func remember(ctx context.Context, connection net.Conn) context.Context {
	from, _ := netip.ParseAddrPort(connection.RemoteAddr().String())
	if encrypted, ok := connection.(*tls.Conn); ok {
		if funnel, ok := encrypted.NetConn().(*ipn.FunnelConn); ok {
			from = funnel.Src
		}
	}
	return context.WithValue(ctx, visitor{}, from.Addr())
}

func passOn(hub *url.URL) http.Handler {
	return &httputil.ReverseProxy{
		Rewrite: func(request *httputil.ProxyRequest) {
			request.SetURL(hub)
			// The hub wants to know with which address somebody came.
			request.Out.Host = request.In.Host
			if from, ok := request.In.Context().Value(visitor{}).(netip.Addr); ok && from.IsValid() {
				request.Out.Header.Set("X-Forwarded-For", from.Unmap().String())
			}
		},
		// Whatever the hub says should arrive at once.
		FlushInterval: -1,
		ErrorHandler: func(answer http.ResponseWriter, _ *http.Request, _ error) {
			http.Error(answer, "The hub is offline.", http.StatusBadGateway)
		},
	}
}
