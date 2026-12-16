package main

import (
	"fmt"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
)

func main() {
	for _, tc := range []struct {
		json  string
		valid bool
	}{
		{`{}`, true},
		{`{"healthCheckConfig":null}`, true},
		{`{"healthCheckConfig":{}}`, true},
		{`{"healthCheckConfig":{"serviceName":""}}`, true},
		{`{"healthCheckConfig":{"serviceName":null}}`, true},
		{`{"healthCheckConfig":{"serviceName":"ready","future":true}}`, true},
		{`{"healthCheckConfig":"ready"}`, false},
		{`{"healthCheckConfig":false}`, false},
		{`{"healthCheckConfig":7}`, false},
		{`{"healthCheckConfig":[]}`, false},
		{`{"healthCheckConfig":{"serviceName":7}}`, false},
	} {
		cc, err := grpc.NewClient("passthrough:///local.invalid", grpc.WithTransportCredentials(insecure.NewCredentials()), grpc.WithDefaultServiceConfig(tc.json))
		fmt.Printf("%s accepted=%v err=%v\n", tc.json, err == nil, err)
		if err == nil {
			cc.Close()
		}
		if (err == nil) != tc.valid {
			panic(tc.json)
		}
	}
}
