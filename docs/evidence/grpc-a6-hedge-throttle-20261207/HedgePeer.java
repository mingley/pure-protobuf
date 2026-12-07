import com.google.gson.Gson;
import io.grpc.CallOptions;
import io.grpc.ManagedChannel;
import io.grpc.MethodDescriptor;
import io.grpc.StatusRuntimeException;
import io.grpc.netty.shaded.io.grpc.netty.NettyChannelBuilder;
import io.grpc.stub.ClientCalls;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.UncheckedIOException;
import java.util.Arrays;
import java.util.Map;
import java.util.concurrent.TimeUnit;

public final class HedgePeer {
    private static final MethodDescriptor.Marshaller<byte[]> BYTES = new MethodDescriptor.Marshaller<>() {
        public InputStream stream(byte[] data) { return new ByteArrayInputStream(data); }
        public byte[] parse(InputStream in) {
            try { return in.readAllBytes(); } catch (IOException e) { throw new UncheckedIOException(e); }
        }
    };

    @SuppressWarnings("unchecked")
    public static void main(String[] args) throws Exception {
        String[] addr = args[0].split(":");
        ManagedChannel channel = NettyChannelBuilder.forAddress(addr[0], Integer.parseInt(addr[1]))
            .usePlaintext().enableRetry().disableServiceConfigLookUp()
            .defaultServiceConfig(new Gson().fromJson(args[1], Map.class)).build();
        try {
            long limit = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
            for (var state = channel.getState(true); state != io.grpc.ConnectivityState.READY;
                 state = channel.getState(true)) {
                var changed = new java.util.concurrent.CountDownLatch(1);
                channel.notifyWhenStateChanged(state, changed::countDown);
                if (!changed.await(limit - System.nanoTime(), TimeUnit.NANOSECONDS)) {
                    throw new AssertionError("channel did not become READY");
                }
            }
            for (int i = 2; i < args.length; ++i) {
                var method = MethodDescriptor.<byte[], byte[]>newBuilder()
                    .setType(MethodDescriptor.MethodType.UNARY)
                    .setFullMethodName("oracle.Hedge/" + args[i])
                    .setRequestMarshaller(BYTES).setResponseMarshaller(BYTES).build();
                try {
                    byte[] out = ClientCalls.blockingUnaryCall(channel, method,
                        CallOptions.DEFAULT.withDeadlineAfter(5, TimeUnit.SECONDS),
                        new byte[]{10, 1, (byte) ('a' + i - 2)});
                    if (!Arrays.equals(out, new byte[]{10, 2, 'o', 'k'})) throw new AssertionError();
                    System.out.println("OK");
                } catch (StatusRuntimeException err) {
                    if (err.getStatus().getCode() != io.grpc.Status.Code.DEADLINE_EXCEEDED && !"scripted".equals(err.getStatus().getDescription())) throw err;
                    System.out.println(err.getStatus().getCode());
                }
            }
        } finally {
            channel.shutdownNow().awaitTermination(3, TimeUnit.SECONDS);
        }
    }
}
