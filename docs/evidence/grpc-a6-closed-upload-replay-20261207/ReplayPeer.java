import com.google.gson.Gson;
import io.grpc.*;
import io.grpc.netty.shaded.io.grpc.netty.NettyChannelBuilder;
import java.net.Socket;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicReference;

public final class ReplayPeer {
    @SuppressWarnings("unchecked")
    public static void main(String[] args) throws Exception {
        String[] addr = args[0].split(":"), gate = args[1].split(":");
        var channel = NettyChannelBuilder.forAddress(addr[0], Integer.parseInt(addr[1]))
            .usePlaintext().enableRetry().disableServiceConfigLookUp()
            .defaultServiceConfig(new Gson().fromJson(args[3], Map.class)).build();
        try {
            var call = channel.newCall(InputPeer.method("Upload", MethodDescriptor.MethodType.CLIENT_STREAMING),InputPeer.opts());
            var end = new CountDownLatch(1);
            var status = new AtomicReference<Status>();
            var replies = new ArrayList<byte[]>();
            call.start(new ClientCall.Listener<>() {
                public void onMessage(byte[] bytes) { replies.add(bytes); }
                public void onClose(Status s, Metadata m) { status.set(s); end.countDown(); }
            }, new Metadata());
            call.request(2);
            call.sendMessage(new byte[]{10,1,'a'});
            if (args[2].equals("live")) {
                try (var s = new Socket(gate[0], Integer.parseInt(gate[1]))) {
                    if (s.getInputStream().read() != 'R') throw new AssertionError("gate");
                }
            }
            call.sendMessage(new byte[]{10,1,'b'});
            call.halfClose();
            if (!end.await(12,TimeUnit.SECONDS)) throw new AssertionError("deadline");
            if (status.get().isOk()) {
                if (replies.size()!=1 || !Arrays.equals(replies.get(0), new byte[]{10,2,'o','k'}))
                    throw new AssertionError("unexpected reply");
            } else if (status.get().getCode()!=Status.Code.UNAVAILABLE || !"scripted".equals(status.get().getDescription()) || !replies.isEmpty())
                throw new AssertionError(status.get());
            System.out.println(status.get().getCode());
        } finally { channel.shutdownNow().awaitTermination(3,TimeUnit.SECONDS); }
    }
}
