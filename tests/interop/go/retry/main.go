// Command retry checks two clients against the same grpc-go TestService script.
// Run from tests/interop/go. The stock interop runner has no A6 test case.
package main

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"os/exec"
	"slices"
	"sync"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	pb "google.golang.org/grpc/interop/grpc_testing"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
)

const policy = `{
  "retryThrottling": {"maxTokens":4,"tokenRatio":1},
  "methodConfig": [{
    "name":[{"service":"grpc.testing.TestService"}],
    "retryPolicy":{"maxAttempts":2,"initialBackoff":"0.001s","maxBackoff":"0.001s",
                   "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}
  }]
}`

type peer struct {
	pb.UnimplementedTestServiceServer
	mu       sync.Mutex
	attempts []string
}

func (p *peer) record(ctx context.Context, method string, bodies ...string) bool {
	prior := metadata.ValueFromIncomingContext(ctx, "grpc-previous-rpc-attempts")
	p.mu.Lock()
	defer p.mu.Unlock()
	p.attempts = append(p.attempts, fmt.Sprintf("%s %q %q", method, bodies, prior))
	return len(prior) > 0
}

func (p *peer) StreamingInputCall(stream pb.TestService_StreamingInputCallServer) error {
	var bodies []string
	var size int32
	for {
		message, err := stream.Recv()
		if err == io.EOF {
			break
		}
		if err != nil {
			return err
		}
		body := message.GetPayload().GetBody()
		bodies = append(bodies, string(body))
		size += int32(len(body))
	}
	// Reject only after observing the entire input and the half-close.
	if !p.record(stream.Context(), "upload", bodies...) {
		stream.SetTrailer(metadata.Pairs("grpc-retry-pushback-ms", "0"))
		return status.Error(codes.Unavailable, "retry upload")
	}
	return stream.SendAndClose(&pb.StreamingInputCallResponse{AggregatedPayloadSize: size})
}

func (p *peer) UnaryCall(ctx context.Context, request *pb.SimpleRequest) (*pb.SimpleResponse, error) {
	body := string(request.GetPayload().GetBody())
	p.record(ctx, "unary", body)
	if body == "stop" {
		if err := grpc.SetTrailer(ctx, metadata.Pairs("grpc-retry-pushback-ms", "-1")); err != nil {
			return nil, err
		}
		return nil, status.Error(codes.Unavailable, "do not retry")
	}
	return &pb.SimpleResponse{}, nil
}

func upload(ctx context.Context, client pb.TestServiceClient, opts ...grpc.CallOption) error {
	stream, err := client.StreamingInputCall(ctx, opts...)
	if err != nil {
		return err
	}
	for _, body := range []string{"left", "", "right"} {
		message := &pb.StreamingInputCallRequest{}
		if body != "" {
			message.Payload = &pb.Payload{Body: []byte(body)}
		}
		if err := stream.Send(message); err != nil {
			return err
		}
	}
	reply, err := stream.CloseAndRecv()
	if err == nil && reply.GetAggregatedPayloadSize() != 9 {
		return fmt.Errorf("unexpected upload reply %v", reply)
	}
	return err
}

func runGo(address string) error {
	conn, err := grpc.NewClient("passthrough:///"+address, grpc.WithNoProxy(),
		grpc.WithTransportCredentials(insecure.NewCredentials()), grpc.WithDefaultServiceConfig(policy))
	if err != nil {
		return err
	}
	defer conn.Close()
	client := pb.NewTestServiceClient(conn)
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	for i, call := range []struct {
		name string
		want codes.Code
	}{
		{"upload", codes.OK}, {"stop", codes.Unavailable}, {"upload", codes.Unavailable},
		{"ok", codes.OK}, {"ok", codes.OK}, {"upload", codes.OK}, {"overflow", codes.Unavailable},
	} {
		switch call.name {
		case "upload":
			err = upload(ctx, client)
		case "overflow":
			err = upload(ctx, client, grpc.MaxRetryRPCBufferSize(16))
		default:
			_, err = client.UnaryCall(ctx, &pb.SimpleRequest{Payload: &pb.Payload{Body: []byte(call.name)}})
		}
		if status.Code(err) != call.want {
			return fmt.Errorf("call %d (%s): got %v, want %s", i+1, call.name, err, call.want)
		}
	}
	return nil
}

func runNative(address string) error {
	cmd := exec.Command("cargo", "test", "--locked", "-p", "pbrs-grpc", "--test", "go_retry", "--", "--ignored", "--nocapture")
	cmd.Dir = "../../.."
	cmd.Env = append(os.Environ(), "PBRS_GO_RETRY_ADDR="+address, "PBRS_GO_RETRY_POLICY="+policy)
	output, err := cmd.CombinedOutput()
	if err != nil {
		return fmt.Errorf("cargo test: %w\n%s", err, output)
	}
	if !bytes.Contains(output, []byte("A6 native client assertions passed")) {
		return fmt.Errorf("native assertions did not run\n%s", output)
	}
	return nil
}

func verify(run func(string) error) error {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return err
	}
	server := grpc.NewServer()
	defer server.Stop()
	p := new(peer)
	pb.RegisterTestServiceServer(server, p)
	go server.Serve(listener)
	if err := run(listener.Addr().String()); err != nil {
		return err
	}

	const (
		first  = `upload ["left" "" "right"] []`
		second = `upload ["left" "" "right"] ["1"]`
		stop   = `unary ["stop"] []`
		ok     = `unary ["ok"] []`
	)
	want := []string{first, second, stop, first, ok, ok, first, second, first}
	p.mu.Lock()
	defer p.mu.Unlock()
	if !slices.Equal(p.attempts, want) {
		return fmt.Errorf("peer saw %q, want %q", p.attempts, want)
	}
	return nil
}

func main() {
	log.SetFlags(0)
	for _, client := range []struct {
		name string
		run  func(string) error
	}{
		{"grpc-go", runGo}, {"pbrs-grpc", runNative},
	} {
		if err := verify(client.run); err != nil {
			log.Fatalf("%s: %v", client.name, err)
		}
		fmt.Printf("%s passed: 7 calls, 9 attempts, ordered replay, pushback, throttling, recovery and overflow\n", client.name)
	}
}
