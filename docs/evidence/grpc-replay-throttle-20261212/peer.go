// Use the same one-string request and response wire format as the Rust peer.
package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

const capBytes = 4 << 20

func call(ctx context.Context, conn *grpc.ClientConn, method, value string) *status.Status {
	input, output := wrapperspb.String(value), new(wrapperspb.StringValue)
	path := "/oracle.End/" + method
	var err error
	if method == "Stream" {
		var stream grpc.ClientStream
		stream, err = conn.NewStream(ctx, &grpc.StreamDesc{ServerStreams: true}, path)
		if err == nil {
			err = stream.SendMsg(input)
		}
		if err == nil {
			err = stream.CloseSend()
		}
		if err == nil {
			err = stream.RecvMsg(output)
		}
	} else {
		err = conn.Invoke(ctx, path, input, output)
	}
	if err == nil {
		if output.Value != "ok" {
			panic("unexpected success payload")
		}
		return nil
	}
	// At maxAttempts grpc-go wraps the last status.
	for errors.Unwrap(err) != nil {
		err = errors.Unwrap(err)
	}
	return status.Convert(err)
}

func main() {
	address, policy, method, scenario := os.Args[1], os.Args[2], os.Args[3], os.Args[4]
	limit := capBytes
	if scenario == "fits" {
		limit *= 2
	}
	opts := []grpc.CallOption{grpc.MaxRetryRPCBufferSize(limit)}
	if scenario == "local" {
		opts = append(opts, grpc.MaxCallSendMsgSize(capBytes))
	}
	conn, err := grpc.NewClient("passthrough:///"+address,
		grpc.WithTransportCredentials(insecure.NewCredentials()),
		grpc.WithDefaultServiceConfig(policy), grpc.WithDefaultCallOptions(opts...))
	if err != nil {
		panic(err)
	}
	defer conn.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	small := func(value string, want codes.Code) {
		got := call(ctx, conn, "Probe", value)
		if got.Code() != want || (want != codes.OK && got.Message() != "probe") {
			panic(fmt.Sprintf("probe %s: %v", value, got))
		}
	}
	overlap := len(os.Args) == 6 && os.Args[5] == "overlap"
	done := make(chan struct{})
	if overlap {
		go func() { defer close(done); small("a", codes.Unavailable) }()
	}
	first := call(ctx, conn, method, strings.Repeat("x", capBytes-4))
	if scenario == "local" {
		if first.Code() != codes.ResourceExhausted {
			panic(first)
		}
	} else if first.Message() != "scripted" {
		panic(first)
	}
	if overlap {
		<-done
		small("b", codes.OK)
	}
	small("x", codes.Unavailable)
	if overlap {
		small("c", codes.OK)
		small("d", codes.OK)
		small("e", codes.Unavailable)
	}
	fmt.Println(int(first.Code()))
}
