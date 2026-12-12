// The one-string requests and responses use the same wire schema as StringValue.
package main

import (
	"context"
	"fmt"
	"io"
	"net"
	"os"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

func check(err error) {
	if err != nil {
		panic(err)
	}
}

// Use the same Send and CloseAndRecv operations as a generated upload client.
func upload(ctx context.Context, conn *grpc.ClientConn, gate net.Conn) {
	stream, err := conn.NewStream(ctx, &grpc.StreamDesc{ClientStreams: true}, "/oracle.Input/Upload")
	check(err)
	call := grpc.GenericClientStream[wrapperspb.StringValue, wrapperspb.StringValue]{ClientStream: stream}
	check(call.Send(wrapperspb.String("a")))
	sendAfter := func(marker byte, value string) error {
		var token [1]byte
		_, err := io.ReadFull(gate, token[:])
		check(err)
		if token[0] != marker {
			panic("unexpected upload gate")
		}
		return call.Send(wrapperspb.String(value))
	}
	check(sendAfter('B', "b"))
	err = sendAfter('C', "c")
	if err == io.EOF {
		fmt.Println("eof")
	} else {
		check(err)
		fmt.Println("accepted")
	}
	reply, err := call.CloseAndRecv()
	if status.Code(err) == codes.Unavailable && status.Convert(err).Message() == "scripted" {
		fmt.Println("UNAVAILABLE")
		return
	}
	check(err)
	if reply.Value != "ok" {
		panic("unexpected upload response")
	}
	fmt.Println("OK")
}

// Keep receiving while SendMsg waits for the transport or a retry.
func lateWrite(call grpc.ClientStream, gate net.Conn, origin time.Time) string {
	var token [1]byte
	_, err := io.ReadFull(gate, token[:])
	check(err)
	if token[0] != 'C' {
		panic("missing rejection")
	}
	message := wrapperspb.String("c")
	start := time.Since(origin).Nanoseconds()
	err = call.SendMsg(message)
	end := time.Since(origin).Nanoseconds()
	outcome := "accepted"
	if err == io.EOF {
		outcome = "eof"
	} else {
		check(err)
		check(call.CloseSend())
	}
	return fmt.Sprintf("write %s %d %d", outcome, start, end)
}

func main() {
	address, sync, producer, config := os.Args[1], os.Args[2], os.Args[3], os.Args[4]
	conn, err := grpc.NewClient("passthrough:///"+address, grpc.WithTransportCredentials(insecure.NewCredentials()), grpc.WithDefaultServiceConfig(config))
	check(err)
	defer conn.Close()
	gate, err := net.DialTimeout("tcp", sync, 5*time.Second)
	check(err)
	defer gate.Close()
	check(gate.SetDeadline(time.Now().Add(8 * time.Second)))
	ctx, cancel := context.WithTimeout(context.Background(), 8*time.Second)
	defer cancel()
	if producer == "upload" {
		upload(ctx, conn, gate)
		return
	}
	call, err := conn.NewStream(ctx, &grpc.StreamDesc{ClientStreams: true, ServerStreams: true}, "/oracle.Input/Bidi")
	check(err)
	check(call.SendMsg(wrapperspb.String("a")))
	var token [1]byte
	_, err = io.ReadFull(gate, token[:])
	check(err)
	if token[0] != 'B' {
		panic("missing server receipt")
	}
	origin := time.Now()
	check(call.SendMsg(wrapperspb.String("b")))
	switch producer {
	case "closed":
		check(call.CloseSend())
	case "open":
	case "late":
		done := make(chan string, 1)
		go func() { done <- lateWrite(call, gate, origin) }()
		defer func() { fmt.Println(<-done) }()
	default:
		panic("unexpected producer")
	}
	headers, err := call.Header()
	check(err)
	if headers == nil {
		fmt.Println("nil-header")
	} else {
		fmt.Println("header-returned")
	}
	if stage := headers.Get("x-stage"); len(stage) > 0 {
		if len(stage) != 1 || stage[0] != "open" {
			panic("unexpected initial metadata")
		}
		fmt.Println("headers")
		_, err = gate.Write([]byte("H"))
		check(err)
	}
	for {
		var reply wrapperspb.StringValue
		err := call.RecvMsg(&reply)
		if err == io.EOF {
			fmt.Println("OK")
			return
		}
		if status.Code(err) == codes.Unavailable && status.Convert(err).Message() == "scripted" {
			fmt.Println("UNAVAILABLE")
			return
		}
		check(err)
		fmt.Println(reply.Value)
		if reply.Value == "early" {
			_, err = gate.Write([]byte("M"))
			check(err)
		}
	}
}
