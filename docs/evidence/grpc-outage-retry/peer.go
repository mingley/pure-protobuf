// Run the same 45 unary requests over a single grpc-go connection.
package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"sync"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

func main() {
	client, err := grpc.NewClient("passthrough:///"+os.Args[1],
		grpc.WithTransportCredentials(insecure.NewCredentials()),
		grpc.WithDefaultServiceConfig(os.Args[2]))
	if err != nil {
		panic(err)
	}
	defer client.Close()
	var results [45]int
	call := func(id int) {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		input := wrapperspb.String(fmt.Sprintf("%02d", id))
		output := new(wrapperspb.StringValue)
		err := client.Invoke(ctx, "/oracle.End/Probe", input, output)
		if err == nil {
			if output.Value != "ok" {
				panic("wrong payload")
			}
			return
		}
		// The max-attempts error wraps the final status at this pin.
		for errors.Unwrap(err) != nil {
			err = errors.Unwrap(err)
		}
		report := status.Convert(err)
		if report.Code() != codes.Unavailable || report.Message() != "outage" {
			panic(err)
		}
		results[id] = int(report.Code())
	}
	for first := 0; first < 32; first += 8 {
		var wave sync.WaitGroup
		for id := first; id < first+8; id++ {
			wave.Go(func() { call(id) })
		}
		wave.Wait()
	}
	for id := 32; id < len(results); id++ {
		call(id)
	}
	if err := json.NewEncoder(os.Stdout).Encode(results); err != nil {
		panic(err)
	}
}
