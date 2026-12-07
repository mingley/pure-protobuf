import com.google.protobuf.MessageLite;
import io.grpc.*;
import io.grpc.binarylog.v1.GrpcLogEntry;
import io.grpc.netty.shaded.io.grpc.netty.NettyChannelBuilder;
import io.grpc.protobuf.services.BinaryLogs;
import io.grpc.protobuf.services.BinaryLogSink;
import io.grpc.stub.ClientCalls;
import io.grpc.stub.MetadataUtils;
import java.io.*;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.concurrent.TimeUnit;

public final class HeaderPeer {
    static final MethodDescriptor.Marshaller<byte[]> RAW = new MethodDescriptor.Marshaller<>() {
        public InputStream stream(byte[] s) { return new ByteArrayInputStream(s); }
        public byte[] parse(InputStream s) {
            try { return s.readAllBytes(); } catch (IOException e) { throw new UncheckedIOException(e); }
        }
    };

    public static void main(String[] args) throws Exception {
        BinaryLogSink sink = new BinaryLogSink() {
            public void close() {}
            public void write(MessageLite message) {
                GrpcLogEntry e = (GrpcLogEntry) message;
                switch (e.getType()) {
                    case EVENT_TYPE_CLIENT_HEADER, EVENT_TYPE_SERVER_HEADER, EVENT_TYPE_SERVER_TRAILER ->
                        System.out.println(HexFormat.of().formatHex(e.toByteArray()));
                    default -> {}
                }
            }
        };
        try (BinaryLog log = BinaryLogs.createBinaryLog(sink, args[1].equals("full") ? "*" : "*{h:" + args[1] + "}")) {
            Metadata m = new Metadata();
            m.put(Metadata.Key.of("a",Metadata.ASCII_STRING_MARSHALLER),"1");
            m.put(Metadata.Key.of("b-long",Metadata.ASCII_STRING_MARSHALLER),"12345");
            m.put(Metadata.Key.of("c",Metadata.ASCII_STRING_MARSHALLER),"3");
            m.put(Metadata.Key.of("d-bin",Metadata.BINARY_BYTE_MARSHALLER),new byte[]{0,-1,-128});
            m.put(Metadata.Key.of("grpc-trace-bin",Metadata.BINARY_BYTE_MARSHALLER),new byte[]{0,1});
            ManagedChannel channel = NettyChannelBuilder.forTarget(args[0]).usePlaintext().setBinaryLog(log).build();
            try {
                var method = MethodDescriptor.<byte[],byte[]>newBuilder().setFullMethodName("trace.Peer/Echo")
                    .setType(MethodDescriptor.MethodType.UNARY).setRequestMarshaller(RAW).setResponseMarshaller(RAW).build();
                Channel rpc = ClientInterceptors.intercept(channel, MetadataUtils.newAttachHeadersInterceptor(m));
                byte[] result = ClientCalls.blockingUnaryCall(rpc,method,CallOptions.DEFAULT.withDeadlineAfter(3,TimeUnit.SECONDS),
                    new byte[]{10,1,97});
                if (!Arrays.equals(result,new byte[]{10,2,111,107})) throw new AssertionError();
            } finally { channel.shutdownNow().awaitTermination(3,TimeUnit.SECONDS); }
        }
    }
}
