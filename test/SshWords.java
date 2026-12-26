package baude.blood;

import com.jcraft.jsch.JSchException;
import java.net.*;

public class SshWords {
    private static void check(Exception cause, String want) {
        String got = Ssh.problem(new JSchException("Session.connect: " + cause, cause));
        if (!want.equals(got)) throw new AssertionError(got);
    }

    public static void main(String[] args) {
        check(new SocketTimeoutException(), "the host didn't answer");
        check(new NoRouteToHostException(), "none of your hosts reaches it now");
        check(new SocketException("ENETUNREACH"), "none of your hosts reaches it now");
        check(new ConnectException("ECONNREFUSED"), "the host refused the connection");
        check(new UnknownHostException(), "no such host");
        check(new JSchException("Auth fail for methods 'publickey'"), "this phone's key isn't in the host's authorized_keys");
        check(new SocketException("Connection reset"), "lost the connection to the host");
        check(new JSchException("session is down"), "lost the connection to the host");
        if (!Ssh.changed("workshop").equals("workshop has another key than the one it was first linked with: unlink it to link it again"))
            throw new AssertionError();
    }
}
