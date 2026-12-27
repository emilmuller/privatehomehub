package main

import (
	"bufio"
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"fmt"
	"io"
	"math/big"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"

	"tailscale.com/net/netns"
	"tailscale.com/tailcfg"
	"tailscale.com/tsnet"
	"tailscale.com/tstest/integration"
	"tailscale.com/tstest/integration/testcontrol"
	"tailscale.com/types/logger"
)

// The part of Tailscale that runs on the internet.
func pretendTailscale(t *testing.T) *testcontrol.Server {
	netns.SetEnabled(false)
	t.Cleanup(func() { netns.SetEnabled(true) })
	control := &testcontrol.Server{
		DERPMap:        integration.RunDERPAndSTUN(t, logger.Discard, "127.0.0.1"),
		DNSConfig:      &tailcfg.DNSConfig{Proxied: true},
		MagicDNSDomain: "tail-scale.ts.net",
		Logf:           logger.Discard,
	}
	control.HTTPTestServer = httptest.NewUnstartedServer(control)
	control.HTTPTestServer.Start()
	t.Cleanup(control.HTTPTestServer.Close)
	return control
}

func device(t *testing.T, control *testcontrol.Server, name string) *tsnet.Server {
	server := &tsnet.Server{
		Dir:        t.TempDir(),
		Hostname:   name,
		ControlURL: control.HTTPTestServer.URL,
		UserLogf:   func(string, ...any) {},
	}
	t.Cleanup(func() { server.Close() })
	return server
}

func certificate(t *testing.T, name string) *tls.Certificate {
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	about := &x509.Certificate{
		SerialNumber: big.NewInt(1),
		DNSNames:     []string{name},
		NotBefore:    time.Now().Add(-time.Hour),
		NotAfter:     time.Now().Add(time.Hour),
	}
	der, err := x509.CreateCertificate(rand.Reader, about, about, &key.PublicKey, key)
	if err != nil {
		t.Fatal(err)
	}
	return &tls.Certificate{Certificate: [][]byte{der}, PrivateKey: key}
}

// Connects the way the computers of Tailscale do for somebody on the internet.
func throughTailscale(ctx context.Context, from, to *tsnet.Server) (net.Conn, error) {
	tailscale, err := to.LocalClient()
	if err != nil {
		return nil, err
	}
	about, err := tailscale.StatusWithoutPeers(ctx)
	if err != nil {
		return nil, err
	}
	place := strings.TrimPrefix(about.Self.PeerAPIURL[0], "http://")
	way, err := from.Dial(ctx, "tcp", place)
	if err != nil {
		return nil, err
	}
	fmt.Fprintf(way, "POST /v0/ingress HTTP/1.1\r\nHost: %s\r\nContent-Length: 0\r\n"+
		"Tailscale-Ingress-Src: 203.0.113.7:1234\r\nTailscale-Ingress-Target: %s:443\r\n\r\n",
		place, strings.TrimSuffix(about.Self.DNSName, "."))
	reader := bufio.NewReader(way)
	answer, err := http.ReadResponse(reader, nil)
	if err != nil {
		return nil, err
	}
	if answer.StatusCode != http.StatusSwitchingProtocols {
		return nil, errors.New(answer.Status)
	}
	return &readFirst{way, reader}, nil
}

type readFirst struct {
	net.Conn
	reader *bufio.Reader
}

func (it *readFirst) Read(into []byte) (int, error) { return it.reader.Read(into) }

func TestSomebodySignsInAndTheInternetGetsToTheHub(t *testing.T) {
	control := pretendTailscale(t)
	control.RequireAuth = true
	hub := httptest.NewServer(http.HandlerFunc(func(answer http.ResponseWriter, request *http.Request) {
		fmt.Fprintf(answer, "%s %s %s", request.Host, request.URL.Path, request.Header["X-Forwarded-For"])
	}))
	defer hub.Close()
	to, _ := url.Parse(hub.URL)

	said := make(chan status, 100)
	server := device(t, control, "home")
	own := certificate(t, "home.tail-scale.ts.net")
	it := &funnel{
		server:      server,
		hub:         to,
		say:         func(now status) { t.Log(now); said <- now },
		certificate: func(*tls.ClientHelloInfo) (*tls.Certificate, error) { return own, nil },
	}
	ctx, cancel := context.WithTimeout(t.Context(), time.Minute)
	defer cancel()
	ended := make(chan error, 1)
	go func() { ended <- it.run(ctx) }()

	next := func(state string) status {
		for {
			select {
			case now := <-said:
				if now.State == state {
					return now
				}
				if now.State == "failed" {
					t.Fatal(now.Error)
				}
			case err := <-ended:
				t.Fatal("it has ended: ", err)
			case <-ctx.Done():
				t.Fatal("it never said ", state)
			}
		}
	}
	page := next("sign_in").URL
	if !strings.Contains(page, "/auth/") {
		t.Fatal(page)
	}
	control.CompleteAuth(page)
	if address := next("open").Address; address != "https://home.tail-scale.ts.net" {
		t.Fatal(address)
	}

	// Somebody on the internet opens it.
	control.RequireAuth = false
	other := device(t, control, "somewhere")
	if _, err := other.Up(ctx); err != nil {
		t.Fatal(err)
	}
	browser := &http.Client{Transport: &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			return throughTailscale(ctx, other, server)
		},
		TLSClientConfig:   &tls.Config{InsecureSkipVerify: true},
		ForceAttemptHTTP2: true,
	}}
	request, _ := http.NewRequestWithContext(ctx, "GET", "https://home.tail-scale.ts.net/way", nil)
	request.Header.Set("X-Forwarded-For", "192.0.2.1")
	answer, err := browser.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer answer.Body.Close()
	words, _ := io.ReadAll(answer.Body)
	// Nobody can say that they are somebody else.
	if got := string(words); got != "home.tail-scale.ts.net /way [203.0.113.7]" {
		t.Fatal(got)
	}
	if answer.ProtoMajor != 2 {
		t.Fatal(answer.Proto)
	}
	cancel()
	if err := <-ended; err != nil {
		t.Fatal(err)
	}
}

func TestOnlyWhoSaysSoWantsToBeForgotten(t *testing.T) {
	for said, forgets := range map[string]bool{"": false, "hello\n": false, "hello\nforget\n": true} {
		if wantsToBeForgotten(strings.NewReader(said)) != forgets {
			t.Error(said)
		}
	}
}
