// Leads people from the internet to the hub with Tailscale Funnel.
//
// The computer with the hub needs no Tailscale of its own for this: the program is a device in somebody's Tailscale
// network by itself, with its own name, and offers nothing but the hub. Tailscale passes on encrypted bytes. The
// certificate of the address and its key are made here and stay here.
//
// It says what is going on with a line of JSON on its standard output whenever that changes (see `says`). It ends when
// its standard input does, and leaves the Tailscale network for good when it reads the line `forget`.
package main

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"log"
	"net/url"
	"os"
	"os/signal"

	"tailscale.com/envknob"
	"tailscale.com/tsnet"
)

func main() {
	dir := flag.String("dir", "", "the folder where this device of the Tailscale network is kept")
	name := flag.String("name", "", "the name of the device, which becomes part of the address")
	to := flag.String("to", "", "the address of the hub on this computer, such as http://127.0.0.1:7480")
	flag.Parse()
	if err := run(*dir, *name, *to); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func run(dir, name, to string) error {
	hub, err := url.Parse(to)
	if err != nil || hub.Host == "" || dir == "" || name == "" {
		return errors.New("--dir, --name and --to are needed")
	}
	// Tailscale would otherwise get a log of what this program does.
	envknob.SetNoLogsNoSupport()
	log.SetOutput(os.Stderr)
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
	defer stop()

	server := &tsnet.Server{Dir: dir, Hostname: name, UserLogf: func(string, ...any) {}}
	defer server.Close()
	says := json.NewEncoder(os.Stdout)
	funnel := &funnel{server: server, hub: hub, say: func(now status) { says.Encode(now) }}

	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	forget := make(chan bool, 1)
	go func() {
		forget <- wantsToBeForgotten(os.Stdin)
		cancel()
	}()
	err = funnel.run(ctx)
	select {
	case isForgotten := <-forget:
		if isForgotten {
			return funnel.forget()
		}
		return nil
	default:
	}
	if ctx.Err() != nil {
		return nil
	}
	return err
}

// Returns at the end of what somebody says, or as soon as they want this device gone.
func wantsToBeForgotten(from io.Reader) bool {
	lines := bufio.NewScanner(from)
	for lines.Scan() {
		if lines.Text() == "forget" {
			return true
		}
	}
	return false
}
