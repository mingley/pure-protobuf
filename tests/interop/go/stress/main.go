// Command stress is the grpc-go end of scripts/grpc-peer-stress.py. Its
// arguments and cases are those of pbrs-grpc/examples/peer_stress.rs.
package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"os/signal"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/encoding/gzip"
	"google.golang.org/grpc/interop"
	pb "google.golang.org/grpc/interop/grpc_testing"
	"google.golang.org/grpc/keepalive"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
)

const limit = 4 << 20

var sizes = []int{0, 1, 16 << 10, 64 << 10, 300 << 10, 1 << 20, limit - 1024}

type mode map[string]string

func parse(text string) mode {
	m := mode{}
	for _, part := range strings.Split(text, ",") {
		key, value, _ := strings.Cut(part, "=")
		m[key] = value
	}
	return m
}

func (m mode) has(key string) bool { _, ok := m[key]; return ok }

func (m mode) number(key string, otherwise int) int {
	if !m.has(key) {
		return otherwise
	}
	n, err := strconv.Atoi(m[key])
	if err != nil {
		log.Fatal(err)
	}
	return n
}

func (m mode) millis(key string) time.Duration {
	return time.Duration(m.number(key, 0)) * time.Millisecond
}

func payload(size int) *pb.Payload { return &pb.Payload{Body: make([]byte, size)} }

func plan(count, size int, interval time.Duration) *pb.StreamingOutputCallRequest {
	request := &pb.StreamingOutputCallRequest{}
	for range count {
		request.ResponseParameters = append(request.ResponseParameters,
			&pb.ResponseParameters{Size: int32(size), IntervalUs: int32(interval.Microseconds())})
	}
	return request
}

func want(err error, code codes.Code) error {
	if status.Code(err) != code {
		return fmt.Errorf("want %s, got %v", code, err)
	}
	return nil
}

func check(what string, got, want int) error {
	if got != want {
		return fmt.Errorf("%s: got %d, want %d", what, got, want)
	}
	return nil
}

type peer struct {
	pb.TestServiceClient
	scale int
	gzip  bool
}

func all(count int, call func(int) error) error {
	var wg sync.WaitGroup
	errs := make([]error, count)
	for i := range count {
		wg.Go(func() { errs[i] = call(i) })
	}
	wg.Wait()
	failed := 0
	var first error
	for _, err := range errs {
		if err != nil {
			failed++
			first = err
		}
	}
	if first != nil {
		return fmt.Errorf("%d of %d failed, such as: %w", failed, count, first)
	}
	return nil
}

func (p peer) unary(ctx context.Context, up, down int) error {
	reply, err := p.UnaryCall(ctx, &pb.SimpleRequest{Payload: payload(up), ResponseSize: int32(down)})
	if err != nil {
		return err
	}
	return check("reply", len(reply.GetPayload().GetBody()), down)
}

func (p peer) upload(ctx context.Context, count, size int) error {
	stream, err := p.StreamingInputCall(ctx)
	if err != nil {
		return err
	}
	for range count {
		if err := stream.Send(&pb.StreamingInputCallRequest{Payload: payload(size)}); err != nil {
			break
		}
	}
	reply, err := stream.CloseAndRecv()
	if err != nil {
		return err
	}
	return check("uploaded", int(reply.AggregatedPayloadSize), count*size)
}

type receiver interface {
	Recv() (*pb.StreamingOutputCallResponse, error)
}

func drain(stream receiver, count, size int, each func()) error {
	got := 0
	for {
		message, err := stream.Recv()
		if err == io.EOF {
			return check("messages", got, count)
		}
		if err != nil {
			return fmt.Errorf("after %d messages: %w", got, err)
		}
		if err := check("message", len(message.GetPayload().GetBody()), size); err != nil {
			return err
		}
		got++
		each()
	}
}

func (p peer) download(ctx context.Context, count, size int, pause time.Duration) error {
	stream, err := p.StreamingOutputCall(ctx, plan(count, size, 0))
	if err != nil {
		return err
	}
	return drain(stream, count, size, func() { time.Sleep(pause) })
}

func (p peer) duplex(ctx context.Context, count, size int, lockstep bool) error {
	stream, err := p.FullDuplexCall(ctx)
	if err != nil {
		return err
	}
	turns := make(chan struct{}, count)
	go func() {
		defer stream.CloseSend()
		for range count {
			request := plan(1, size, 0)
			request.Payload = payload(size)
			if stream.Send(request) != nil {
				return
			}
			if lockstep {
				select {
				case <-turns:
				case <-stream.Context().Done():
					return
				}
			}
		}
	}()
	return drain(stream, count, size, func() { turns <- struct{}{} })
}

func (p peer) run(ctx context.Context, name string) error {
	scale := p.scale
	switch name {
	case "sizes":
		for _, size := range sizes {
			for _, call := range []struct {
				name string
				err  error
			}{
				{"unary", p.unary(ctx, size, size)},
				{"upload", p.upload(ctx, 3, size)},
				{"download", p.download(ctx, 3, size, 0)},
				{"lockstep", p.duplex(ctx, 3, size, true)},
				{"duplex", p.duplex(ctx, 3, size, false)},
			} {
				if call.err != nil {
					return fmt.Errorf("%s %d: %w", call.name, size, call.err)
				}
			}
		}
		return nil
	case "over_limit":
		return p.overLimit(ctx)
	case "many_unary":
		return all(1000*scale, func(int) error { return p.unary(ctx, 100, 1000) })
	case "many_large":
		return all(60*scale, func(i int) error { return p.unary(ctx, sizes[i%6], sizes[(i+3)%6]) })
	case "many_streams":
		return all(100*scale, func(i int) error {
			switch i % 3 {
			case 0:
				return p.upload(ctx, 20, 10_000)
			case 1:
				return p.download(ctx, 20, 10_000, 0)
			default:
				return p.duplex(ctx, 20, 10_000, i%2 == 0)
			}
		})
	case "long_download":
		return p.download(ctx, 20_000*scale, 1000, 0)
	case "long_upload":
		return p.upload(ctx, 20_000*scale, 1000)
	case "long_duplex":
		return p.duplex(ctx, 5_000*scale, 2000, false)
	case "bulk_download":
		return p.download(ctx, 100*scale, 1<<20, 0)
	case "bulk_upload":
		return p.upload(ctx, 100*scale, 1<<20)
	case "bulk_duplex":
		return p.duplex(ctx, 200*scale, 64<<10, false)
	case "slow_reader":
		return all(5, func(i int) error {
			if i < 4 {
				return p.download(ctx, 60, 60_000, 20*time.Millisecond)
			}
			for range 50 {
				if err := p.unary(ctx, 1000, 20_000); err != nil {
					return err
				}
				time.Sleep(10 * time.Millisecond)
			}
			return nil
		})
	case "slow_tail":
		return errors.Join(p.download(ctx, 60, 1000, 40*time.Millisecond), p.download(ctx, 40, 50_000, 40*time.Millisecond))
	case "stalled_reader":
		return p.stalledReader(ctx)
	case "cancel":
		return p.cancel(ctx)
	case "deadline":
		err := all(200, func(i int) error {
			short, cancel := context.WithTimeout(ctx, time.Duration(1+i%100)*time.Millisecond)
			defer cancel()
			stream, err := p.StreamingOutputCall(short, plan(2, 1000, 600*time.Millisecond))
			if err == nil {
				_, err = stream.Recv()
			}
			return want(err, codes.DeadlineExceeded)
		})
		return errors.Join(err, p.unary(ctx, 1, 1))
	case "early_status":
		return p.earlyStatus(ctx)
	case "metadata":
		return p.metadata(ctx)
	case "idle":
		for range 4 {
			if err := p.unary(ctx, 100, 100_000); err != nil {
				return err
			}
			time.Sleep(700 * time.Millisecond)
		}
		return nil
	case "steady":
		until := time.Now().Add(time.Duration(2*scale) * time.Second)
		return all(32, func(i int) error {
			for time.Now().Before(until) {
				call := func() error { return p.unary(ctx, 100, 10_000) }
				if i%4 == 0 {
					call = func() error { return p.duplex(ctx, 5, 5_000, true) }
				}
				if err := call(); err != nil {
					return err
				}
			}
			return nil
		})
	case "drain":
		time.AfterFunc(300*time.Millisecond, func() { fmt.Println("READY") })
		return all(20, func(int) error {
			stream, err := p.StreamingOutputCall(ctx, plan(50, 5000, 20*time.Millisecond))
			if err != nil {
				return err
			}
			return drain(stream, 50, 5000, func() {})
		})
	}
	return fmt.Errorf("unknown case %s", name)
}

func (p peer) overLimit(ctx context.Context) error {
	if err := want(p.unary(ctx, limit+1, 0), codes.ResourceExhausted); err != nil {
		return fmt.Errorf("request: %w", err)
	}
	if err := want(p.unary(ctx, 0, limit), codes.ResourceExhausted); err != nil {
		return fmt.Errorf("reply: %w", err)
	}
	for range 5 {
		stream, err := p.StreamingInputCall(ctx)
		if err != nil {
			return err
		}
		stream.Send(&pb.StreamingInputCallRequest{Payload: payload(limit + 1)})
		for range 100 {
			if stream.Send(&pb.StreamingInputCallRequest{Payload: payload(100_000)}) != nil {
				break
			}
		}
		_, err = stream.CloseAndRecv()
		if err := want(err, codes.ResourceExhausted); err != nil {
			return fmt.Errorf("upload: %w", err)
		}
	}
	if err := want(p.download(ctx, 3, limit, 0), codes.ResourceExhausted); err != nil {
		if !strings.Contains(err.Error(), "ResourceExhausted") {
			return fmt.Errorf("download: %w", err)
		}
	}
	return p.unary(ctx, 1, 1)
}

func (p peer) stalledReader(ctx context.Context) error {
	var held []receiver
	for range 3 {
		stream, err := p.StreamingOutputCall(ctx, plan(200, 10_000, 0))
		if err != nil {
			return err
		}
		held = append(held, stream)
	}
	time.Sleep(200 * time.Millisecond)
	for range 20 {
		short, cancel := context.WithTimeout(ctx, 5*time.Second)
		err := p.unary(short, 1000, 1000)
		cancel()
		if err != nil {
			return fmt.Errorf("next to streams that nobody reads: %w", err)
		}
	}
	for _, stream := range held {
		if err := drain(stream, 200, 10_000, func() {}); err != nil {
			return err
		}
	}
	return nil
}

func (p peer) cancel(ctx context.Context) error {
	for round := range 3 * p.scale {
		err := all(100, func(i int) error {
			if i%2 == 0 {
				short, cancel := context.WithCancel(ctx)
				time.AfterFunc(time.Duration(i*40*round)*time.Microsecond, cancel)
				if err := p.unary(short, 100, 100_000); err != nil {
					return want(err, codes.Canceled)
				}
				return nil
			}
			short, cancel := context.WithCancel(ctx)
			defer cancel()
			stream, err := p.FullDuplexCall(short)
			if err != nil {
				return err
			}
			if err := stream.Send(plan(50, 10_000, 0)); err != nil {
				return err
			}
			if _, err := stream.Recv(); err != nil {
				return err
			}
			cancel()
			for err == nil {
				_, err = stream.Recv()
			}
			return want(err, codes.Canceled)
		})
		if err := errors.Join(err, p.unary(ctx, 1, 1)); err != nil {
			return err
		}
	}
	return nil
}

func (p peer) earlyStatus(ctx context.Context) error {
	err := all(50, func(int) error {
		stream, err := p.FullDuplexCall(ctx)
		if err != nil {
			return err
		}
		sent := make(chan error, 1)
		go func() {
			first := plan(1, 1000, 0)
			first.Payload = payload(1000)
			stream.Send(first)
			stream.Send(&pb.StreamingOutputCallRequest{ResponseStatus: &pb.EchoStatus{
				Code: int32(codes.FailedPrecondition), Message: "stop"}})
			for range 1000 {
				if stream.Send(&pb.StreamingOutputCallRequest{Payload: payload(20_000)}) != nil {
					sent <- nil
					return
				}
			}
			if p.gzip {
				// Compressed, all of it fits in the flow-control window.
				sent <- nil
				return
			}
			sent <- errors.New("sent everything to a finished call")
		}()
		if _, err := stream.Recv(); err != nil {
			return err
		}
		_, err = stream.Recv()
		return errors.Join(want(err, codes.FailedPrecondition), <-sent)
	})
	if err != nil {
		return err
	}
	stream, err := p.FullDuplexCall(ctx)
	if err != nil {
		return err
	}
	stream.CloseSend()
	if _, err := stream.Recv(); err != io.EOF {
		return fmt.Errorf("empty stream: %w", err)
	}
	return p.unary(ctx, 1, 1)
}

func (p peer) metadata(ctx context.Context) error {
	for _, size := range []int{0, 1, 1000, 6000} {
		text, binary := strings.Repeat("v", size), strings.Repeat("\xfe", size/8)
		var header, trailer metadata.MD
		_, err := p.UnaryCall(metadata.AppendToOutgoingContext(ctx, "x-grpc-test-echo-initial", text,
			"x-grpc-test-echo-trailing-bin", binary), &pb.SimpleRequest{ResponseSize: 10},
			grpc.Header(&header), grpc.Trailer(&trailer))
		if err != nil {
			return err
		}
		if got := header.Get("x-grpc-test-echo-initial"); len(got) != 1 || got[0] != text {
			return fmt.Errorf("initial metadata of %d bytes", size)
		}
		if got := trailer.Get("x-grpc-test-echo-trailing-bin"); len(got) != 1 || got[0] != binary {
			return fmt.Errorf("trailing metadata of %d bytes", size/8)
		}
	}
	_, err := p.UnaryCall(metadata.AppendToOutgoingContext(ctx, "x-grpc-test-echo-initial",
		strings.Repeat("v", 30_000)), &pb.SimpleRequest{})
	fmt.Println("  huge metadata:", status.Code(err))
	message := "\t\ntest with whitespace\r\nand Unicode BMP \u263a and non-BMP \U0001f608\t\n"
	for _, message := range []string{message, strings.Repeat(message, 20)} {
		_, err := p.UnaryCall(ctx, &pb.SimpleRequest{ResponseStatus: &pb.EchoStatus{
			Code: int32(codes.Aborted), Message: message}})
		if status.Code(err) != codes.Aborted || status.Convert(err).Message() != message {
			return fmt.Errorf("status message: %v", err)
		}
	}
	return p.unary(ctx, 1, 1)
}

func call(port string, m mode, cases string) bool {
	creds := insecure.NewCredentials()
	if m.has("tls") {
		var err error
		if creds, err = credentials.NewClientTLSFromFile(tlsData+"ca.crt", "localhost"); err != nil {
			log.Fatal(err)
		}
	}
	options := []grpc.DialOption{grpc.WithTransportCredentials(creds)}
	if m.has("gzip") {
		options = append(options, grpc.WithDefaultCallOptions(grpc.UseCompressor(gzip.Name)))
	}
	if m.has("ping") {
		options = append(options, grpc.WithKeepaliveParams(keepalive.ClientParameters{
			Time: m.millis("ping"), PermitWithoutStream: true}))
	}
	if m.has("window") {
		// Turns bandwidth PINGs off.
		options = append(options, grpc.WithInitialWindowSize(int32(m.number("window", 0))),
			grpc.WithInitialConnWindowSize(int32(m.number("window", 0))))
	}
	conn, err := grpc.NewClient("127.0.0.1:"+port, options...)
	if err != nil {
		log.Fatal(err)
	}
	defer conn.Close()
	p := peer{pb.NewTestServiceClient(conn), m.number("scale", 1), m.has("gzip")}
	passed := true
	for _, name := range strings.Split(cases, ",") {
		start := time.Now()
		ctx, cancel := context.WithTimeout(context.Background(), time.Duration(m.number("limit", 60))*time.Second)
		err := p.run(ctx, name)
		hang := ctx.Err() != nil
		cancel()
		took := time.Since(start).Milliseconds()
		if hang {
			err = fmt.Errorf("HANG: %w", err)
		}
		if err != nil {
			fmt.Printf("FAIL %s %d ms: %v\n", name, took, err)
			passed = false
		} else {
			fmt.Printf("ok %s %d ms\n", name, took)
		}
	}
	return passed
}

func serve(port string, m mode) {
	options := []grpc.ServerOption{}
	if m.has("tls") {
		creds, err := credentials.NewServerTLSFromFile(tlsData+"server.crt", tlsData+"server.key")
		if err != nil {
			log.Fatal(err)
		}
		options = append(options, grpc.Creds(creds))
	}
	if m.has("streams") {
		options = append(options, grpc.MaxConcurrentStreams(uint32(m.number("streams", 0))))
	}
	params := keepalive.ServerParameters{MaxConnectionAge: m.millis("age"), Time: m.millis("ping")}
	if params != (keepalive.ServerParameters{}) {
		options = append(options, grpc.KeepaliveParams(params))
	}
	if m.has("permit") {
		options = append(options, grpc.KeepaliveEnforcementPolicy(
			keepalive.EnforcementPolicy{MinTime: m.millis("permit"), PermitWithoutStream: true}))
	}
	server := grpc.NewServer(options...)
	pb.RegisterTestServiceServer(server, interop.NewTestServer())
	listener, err := net.Listen("tcp", "127.0.0.1:"+port)
	if err != nil {
		log.Fatal(err)
	}
	term := make(chan os.Signal, 1)
	signal.Notify(term, syscall.SIGTERM)
	stopped := make(chan struct{})
	go func() {
		<-term
		server.GracefulStop()
		close(stopped)
	}()
	if err := server.Serve(listener); err != nil {
		log.Fatal(err)
	}
	<-stopped
}

var tlsData = strings.TrimSuffix(os.Getenv("PEER_STRESS_TLS_DATA"), "/") + "/"

func main() {
	log.SetFlags(0)
	if len(os.Args) < 4 || bytes.ContainsAny([]byte(os.Args[2]), ":") {
		log.Fatal("usage: stress serve|call PORT MODE [CASES]")
	}
	m := parse(os.Args[3])
	if os.Args[1] == "serve" {
		serve(os.Args[2], m)
	} else if !call(os.Args[2], m, os.Args[4]) {
		os.Exit(1)
	}
}
