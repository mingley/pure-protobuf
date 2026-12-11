package main

import (
	"context"
	"fmt"
	"net"
	"sync/atomic"
	"testing"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/health"
	pb "google.golang.org/grpc/health/grpc_health_v1"
	"google.golang.org/grpc/resolver"
	"google.golang.org/grpc/resolver/dns"
	"google.golang.org/grpc/stats"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/proto"
)

// Begin fires after the call has read its method config. DelayedPickComplete
// verifies that the call actually had to wait for a connection.
type pickEvents struct {
	begin   chan bool
	delayed atomic.Bool
}

func (*pickEvents) TagConn(ctx context.Context, _ *stats.ConnTagInfo) context.Context { return ctx }
func (*pickEvents) HandleConn(context.Context, stats.ConnStats)                       {}
func (*pickEvents) TagRPC(ctx context.Context, _ *stats.RPCTagInfo) context.Context   { return ctx }
func (p *pickEvents) HandleRPC(_ context.Context, event stats.RPCStats) {
	switch e := event.(type) {
	case *stats.Begin:
		select {
		case p.begin <- e.FailFast:
		default:
		}
	case *stats.DelayedPickComplete:
		p.delayed.Store(true)
	}
}

const largeService = "too long for sixteen bytes"

func serveCountedHealth(t *testing.T, calls *atomic.Int32) int {
	t.Helper()
	server := grpc.NewServer(grpc.UnaryInterceptor(func(ctx context.Context, req any, _ *grpc.UnaryServerInfo, next grpc.UnaryHandler) (any, error) {
		calls.Add(1)
		return next(ctx, req)
	}))
	t.Cleanup(server.Stop)
	hs := health.NewServer()
	hs.SetServingStatus(largeService, pb.HealthCheckResponse_SERVING)
	pb.RegisterHealthServer(server, hs)
	port := 0
	for _, host := range []string{"127.0.0.1", "127.0.0.2"} {
		listener, err := net.Listen("tcp4", fmt.Sprintf("%s:%d", host, port))
		if err != nil {
			t.Fatal(err)
		}
		port = listener.Addr().(*net.TCPAddr).Port
		go server.Serve(listener)
	}
	return port
}

func TestDNSRequestLimit(t *testing.T) {
	if size := proto.Size(&pb.HealthCheckRequest{Service: largeService}); size != 28 {
		t.Fatalf("request size %d, want 28 bytes", size)
	}
	dns.SetMinResolutionInterval(time.Millisecond)
	t.Run("invalid_first", func(t *testing.T) { checkDNSLimit(t, true) })
	t.Run("delayed_connection", func(t *testing.T) { checkDNSLimit(t, false) })
}

func checkDNSLimit(t *testing.T, invalid bool) {
	const initial = `grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"pick_first":{}}]}}]`
	const capped = `grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"pick_first":{}}],"methodConfig":[{"name":[{}],"maxRequestMessageBytes":16}]}}]`
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	var calls atomic.Int32
	port := serveCountedHealth(t, &calls)
	conn, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	var rr atomic.Value
	first := initial
	if invalid {
		first = "grpc_config=[{"
	}
	rr.Store([][]string{{first}})
	go serveDNS(conn, &rr)
	m := &monitor{resolver.Get("dns"), make(chan resolver.Resolver, 1), make(chan result, 8)}
	events := &pickEvents{begin: make(chan bool, 1)}
	release := make(chan struct{})
	dial := func(ctx context.Context, addr string) (net.Conn, error) {
		select {
		case <-release:
			return (&net.Dialer{}).DialContext(ctx, "tcp4", addr)
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	}
	cc, err := grpc.NewClient(fmt.Sprintf("dns://%s/a2.test.:%d", conn.LocalAddr(), port),
		grpc.WithTransportCredentials(insecure.NewCredentials()), grpc.WithNoProxy(),
		grpc.WithResolvers(m), grpc.WithStatsHandler(events), grpc.WithContextDialer(dial))
	if err != nil {
		t.Fatal(err)
	}
	defer cc.Close()
	cc.Connect()
	var r resolver.Resolver
	select {
	case r = <-m.built:
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}
	// A malformed document can cause another DNS query before ResolveNow.
	// Synchronize on the resolver's actual response and the parsed method cap.
	awaitConfig := func(want string, limit int) {
		t.Helper()
		for {
			select {
			case got := <-m.updates:
				if got.Addresses != 2 {
					t.Fatalf("got %d addresses", got.Addresses)
				}
				if got.Resolver != want {
					continue
				}
				size := cc.GetMethodConfig(pb.Health_Check_FullMethodName).MaxReqSize
				if (size == nil && limit == 0) || (size != nil && *size == limit) {
					return
				}
			case <-ctx.Done():
				t.Fatalf("waiting for %s config, limit %d: %v", want, limit, ctx.Err())
			}
		}
	}
	update := func(txt string, limit int) {
		rr.Store([][]string{{txt}})
		r.ResolveNow(resolver.ResolveNowOptions{})
		awaitConfig("valid", limit)
	}
	client := pb.NewHealthClient(cc)
	issue := func(name string, opts ...grpc.CallOption) codes.Code {
		_, err := client.Check(ctx, &pb.HealthCheckRequest{Service: name}, append(opts, grpc.WaitForReady(true))...)
		return status.Code(err)
	}
	requireWaitingAttempt := func() {
		t.Helper()
		select {
		case failFast := <-events.begin:
			if failFast {
				t.Fatal("wait-for-ready not applied")
			}
		case <-ctx.Done():
			t.Fatal(ctx.Err())
		}
	}
	check := func(label string, got, want codes.Code, n int32) {
		t.Helper()
		if got != want || calls.Load() != n {
			t.Fatalf("%s: status %s, backend calls %d, want %s and %d", label, got, calls.Load(), want, n)
		}
		t.Logf("%s: %s, backend calls %d", label, got, n)
	}
	var n int32
	if invalid {
		awaitConfig("error", 0)
		close(release)
		// Both calls complete before the resolver can receive a valid answer.
		check("first", issue(largeService), codes.Unavailable, 0)
		requireWaitingAttempt()
		check("first with local limit", issue(largeService, grpc.MaxCallSendMsgSize(16)), codes.Unavailable, 0)
		update(capped, 16)
	} else {
		awaitConfig("valid", 0)
		done := make(chan codes.Code, 1)
		go func() { done <- issue(largeService) }()
		requireWaitingAttempt()
		update(capped, 16)
		select {
		case early := <-done:
			t.Fatalf("completed before connection: %s", early)
		default:
		}
		close(release)
		n = 1
		check("waiting", <-done, codes.OK, n)
		if !events.delayed.Load() {
			t.Fatal("no delayed pick recorded")
		}
	}
	check("fresh", issue(largeService), codes.ResourceExhausted, n)
	check("small", issue(""), codes.OK, n+1)
	update(initial, 0)
	check("local limit alone", issue(largeService, grpc.MaxCallSendMsgSize(16)), codes.ResourceExhausted, n+1)
	check("neither limit", issue(largeService), codes.OK, n+2)
}
