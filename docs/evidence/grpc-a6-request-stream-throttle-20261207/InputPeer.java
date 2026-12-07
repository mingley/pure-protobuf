import com.google.gson.Gson;
import io.grpc.*;
import io.grpc.netty.shaded.io.grpc.netty.NettyChannelBuilder;
import io.grpc.stub.ClientCalls;
import java.io.*;
import java.net.Socket;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicReference;

public final class InputPeer {
    static final MethodDescriptor.Marshaller<byte[]> BYTES = new MethodDescriptor.Marshaller<>() {
        public InputStream stream(byte[] data) { return new ByteArrayInputStream(data); }
        public byte[] parse(InputStream in) {
            try { return in.readAllBytes(); } catch (IOException e) { throw new UncheckedIOException(e); }
        }
    };
    static MethodDescriptor<byte[],byte[]> method(String name, MethodDescriptor.MethodType type) {
        return MethodDescriptor.<byte[],byte[]>newBuilder().setType(type)
            .setFullMethodName("oracle.Input/" + name).setRequestMarshaller(BYTES)
            .setResponseMarshaller(BYTES).build();
    }
    static CallOptions opts() { return CallOptions.DEFAULT.withDeadlineAfter(12, TimeUnit.SECONDS); }
    static void unary(ManagedChannel channel, String name) {
        try {
            ClientCalls.blockingUnaryCall(channel, method(name, MethodDescriptor.MethodType.UNARY),
                                         opts(), new byte[]{10,1,'u'});
            throw new AssertionError("expected failure");
        } catch (StatusRuntimeException e) {
            if (e.getStatus().getCode() != Status.Code.UNAVAILABLE ||
                !"scripted".equals(e.getStatus().getDescription())) throw e;
        }
    }
    @SuppressWarnings("unchecked")
    public static void main(String[] args) throws Exception {
        String[] addr = args[0].split(":"), sync = args[1].split(":");
        boolean upload = args[2].equals("Upload"), held = args[3].equals("held");
        boolean cancel = args[3].equals("cancel"), ok = args[3].endsWith("ok");
        var channel = NettyChannelBuilder.forAddress(addr[0], Integer.parseInt(addr[1]))
            .usePlaintext().enableRetry().disableServiceConfigLookUp()
            .defaultServiceConfig(new Gson().fromJson(args[4], Map.class)).build();
        try {
            for (int i = 0; i < Integer.parseInt(args[5]); ++i) unary(channel, "Prime");
            var type = upload ? MethodDescriptor.MethodType.CLIENT_STREAMING : MethodDescriptor.MethodType.BIDI_STREAMING;
            var call = channel.newCall(method(args[2], type), opts());
            var opened = new CountDownLatch(1);
            var first = new CountDownLatch(1);
            var end = new CountDownLatch(1);
            var status = new AtomicReference<Status>();
            var replies = new ArrayList<byte[]>();
            call.start(new ClientCall.Listener<>() {
                public void onHeaders(Metadata metadata) { opened.countDown(); }
                public void onMessage(byte[] bytes) { replies.add(bytes); first.countDown(); }
                public void onClose(Status s, Metadata metadata) { status.set(s); end.countDown(); }
            }, new Metadata());
            call.request(4);
            call.sendMessage(new byte[]{10,1,'a'});
            call.sendMessage(new byte[]{10,1,'b'});
            call.halfClose();
            if (held || cancel) {
                try (var socket = new Socket(sync[0], Integer.parseInt(sync[1]))) {
                    if (socket.getInputStream().read() != 'R') throw new AssertionError("missing gate");
                }
                if (!opened.await(5, TimeUnit.SECONDS)) throw new AssertionError("missing headers");
                if (!upload && !first.await(5, TimeUnit.SECONDS)) throw new AssertionError("missing item");
                if (held) unary(channel, "Probe");
                call.cancel("local cancel", null);
            }
            if (!end.await(13, TimeUnit.SECONDS)) throw new AssertionError("no final status");
            var expected = held || cancel ? Status.Code.CANCELLED : ok ? Status.Code.OK :
                args[3].endsWith("qualifying") ? Status.Code.UNAVAILABLE : Status.Code.INVALID_ARGUMENT;
            if (status.get().getCode() != expected) throw new AssertionError(status.get());
            if (!held && !cancel && !ok && !"stream-terminal".equals(status.get().getDescription()))
                throw new AssertionError(status.get());
            if (replies.size() != ((!args[3].startsWith("trailers-") && (!upload || ok)) ? 1 : 0)) throw new AssertionError(replies.size());
            for (byte[] reply : replies)
                if (!Arrays.equals(reply, new byte[]{10,2,'o','k'})) throw new AssertionError("reply bytes");
            if (!held) unary(channel, "Probe");
        } finally {
            channel.shutdownNow().awaitTermination(3, TimeUnit.SECONDS);
        }
    }
}
