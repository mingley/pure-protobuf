// Run the unary sequences in oracle.py using the pinned grpc-go client.
// StringValue has the same one-string wire format as the native hello fixture.
package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

func main() {
	conn, err := grpc.NewClient("passthrough:///"+os.Args[1], grpc.WithTransportCredentials(insecure.NewCredentials()), grpc.WithDefaultServiceConfig(os.Args[2]))
	if err != nil {
		panic(err)
	}
	defer conn.Close()

	for i, method := range os.Args[3:] {
		ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
		var reply wrapperspb.StringValue
		err = conn.Invoke(ctx, "/oracle.Throttle/"+method, wrapperspb.String(string(rune('a'+i))), &reply)
		cancel()
		if err == nil {
			if reply.Value != "ok" {
				panic("unexpected reply")
			}
			fmt.Println("OK")
			continue
		}
		// grpc-go wraps the final server error when it reaches maxAttempts.
		for errors.Unwrap(err) != nil {
			err = errors.Unwrap(err)
		}
		if status.Convert(err).Message() != "scripted" {
			panic(err)
		}
		switch status.Code(err) {
		case codes.Unavailable:
			fmt.Println("UNAVAILABLE")
		case codes.InvalidArgument:
			fmt.Println("INVALID_ARGUMENT")
		default:
			panic(err)
		}
	}
}
