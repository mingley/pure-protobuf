// Compare the native service_config tests with the pinned grpc-go client.
package main

import (
	"context"
	"errors"
	"fmt"
	"net"
	"strings"
	"testing"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	pb "google.golang.org/grpc/health/grpc_health_v1"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/resolver"
	"google.golang.org/grpc/resolver/manual"
	"google.golang.org/grpc/status"
)

type refreshPeer struct {
	pb.UnimplementedHealthServer
	starts chan string
	gates  map[string]chan struct{}
}

func (p *refreshPeer) Check(ctx context.Context, req *pb.HealthCheckRequest) (*pb.HealthCheckResponse, error) {
	name := req.GetService()
	previous := metadata.ValueFromIncomingContext(ctx, "grpc-previous-rpc-attempts")
	select {
	case p.starts <- fmt.Sprintf("%s%v", name, previous):
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	if gate := p.gates[name]; gate != nil {
		select {
		case <-gate:
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	}
	switch name {
	case "credit", "recover":
		return &pb.HealthCheckResponse{}, nil
	case "held deadline", "fresh deadline":
		return nil, status.Error(codes.DeadlineExceeded, "scripted")
	default:
		return nil, status.Error(codes.Unavailable, "scripted")
	}
}

func TestRefresh(t *testing.T) {
	t.Run("credit_before_deadline", func(t *testing.T) { checkRefresh(t, false) })
	t.Run("three_together", func(t *testing.T) { checkRefresh(t, true) })
}

func checkRefresh(t *testing.T, together bool) {
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	credit, fail := make(chan struct{}), make(chan struct{})
	if together {
		fail = credit
	}
	peer := &refreshPeer{
		starts: make(chan string, 32),
		gates:  map[string]chan struct{}{"credit": credit, "held deadline": fail, "held": fail},
	}
	server := grpc.NewServer()
	pb.RegisterHealthServer(server, peer)
	go server.Serve(listener)
	defer server.Stop()

	// grpc-go requires positive backoff. Only attempt counts are compared.
	const policy = `{
        "retryThrottling":{"maxTokens":%d,"tokenRatio":%d},
        "methodConfig":[{"name":[{}],"retryPolicy":{
            "maxAttempts":%d,"initialBackoff":"0.001s","maxBackoff":"0.001s",
            "backoffMultiplier":1,"retryableStatusCodes":[%s]
        }}]
    }`
	r := manual.NewBuilderWithScheme("budget")
	addresses := []resolver.Address{{Addr: listener.Addr().String()}}
	r.InitialState(resolver.State{Addresses: addresses})
	conn, err := grpc.NewClient("budget:///peer",
		grpc.WithResolvers(r), grpc.WithTransportCredentials(insecure.NewCredentials()),
		grpc.WithDefaultServiceConfig(fmt.Sprintf(policy, 4, 1, 2, `"UNAVAILABLE","DEADLINE_EXCEEDED"`)))
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	client := pb.NewHealthClient(conn)
	start := func(name string, want codes.Code) func() {
		done := make(chan error, 1)
		go func() {
			_, err := client.Check(ctx, &pb.HealthCheckRequest{Service: name})
			done <- err
		}()
		return func() {
			t.Helper()
			err := <-done
			// Check the peer's own error even when grpc-go wraps it at the limit.
			for errors.Unwrap(err) != nil {
				err = errors.Unwrap(err)
			}
			if status.Code(err) != want || (err != nil && status.Convert(err).Message() != "scripted") {
				t.Fatalf("%s: got %v, want %s", name, err, want)
			}
		}
	}
	expect := func(want string) {
		t.Helper()
		select {
		case got := <-peer.starts:
			if got != want {
				t.Fatalf("handler saw %q, want %q", got, want)
			}
		case <-ctx.Done():
			t.Fatalf("waiting for %q: %v", want, ctx.Err())
		}
	}
	// [] means no previous-attempts header. [1] and [2] identify retries.
	call := func(name string, code codes.Code, headers string) {
		t.Helper()
		start(name, code)()
		for _, h := range strings.Fields(headers) {
			expect(name + h)
		}
	}
	call("prime", codes.Unavailable, "[] [1]")
	ok := start("credit", codes.OK)
	expect("credit[]")
	deadline := start("held deadline", codes.DeadlineExceeded)
	expect("held deadline[]")
	var unavailable func()
	if together {
		unavailable = start("held", codes.Unavailable)
		expect("held[]")
	}
	cc := r.CC()
	updated := cc.ParseServiceConfig(fmt.Sprintf(policy, 8, 3, 3, `"UNAVAILABLE"`))
	if updated.Err != nil {
		t.Fatal(updated.Err)
	}
	if err := cc.UpdateState(resolver.State{Addresses: addresses, ServiceConfig: updated}); err != nil {
		t.Fatal(err)
	}
	close(credit)
	ok()
	if !together {
		close(fail)
	}
	deadline()
	if together {
		unavailable()
	}

	// Old calls keep the old throttler. New calls start at eight tokens.
	call("next", codes.Unavailable, "[] [1] [2]")
	call("recover", codes.OK, "[]")
	call("after credit", codes.Unavailable, "[] [1] [2]")
	call("debit", codes.Unavailable, "[]")
	call("recover", codes.OK, "[]")
	call("fresh deadline", codes.DeadlineExceeded, "[]")
	call("last", codes.Unavailable, "[] [1] [2]")
	if len(peer.starts) != 0 {
		t.Fatalf("unexpected attempt %s", <-peer.starts)
	}
}
