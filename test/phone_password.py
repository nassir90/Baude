"""Optional password setup fixture. Run sign_in ssh_password with Paramiko 5.1.0 in a disposable virtualenv."""
import contextlib
import pathlib
import socket
import subprocess
import tempfile
import threading

# Only this constant is executed, with no inherited HOME, no interpolated client input.
ADD = (r"""set -eu; umask 077; cd || exit 1; mkdir -p .ssh; cd .ssh; """
       r"""IFS= read -r line; set -f; set -- $line; [ $# = 3 ]; """
       r"""if [ -e authorized_keys ]; then """
       r"""if grep -Fq -- "$2" authorized_keys; then exit 0; else [ $? = 1 ]; fi; fi; """
       r"""printf '\n%s\n' "$line" >> authorized_keys""").encode()


def run(p, add_host, wrong):
    import paramiko as ssh
    user, password = "keeper", "BlueRoof28"
    host = ssh.ECDSAKey.generate()
    log = []
    transports = []
    stopped = threading.Event()

    def pipe(source, target):
        with contextlib.suppress(EOFError, OSError):
            while data := source.recv(65536):
                target.sendall(data)
        target.close()

    def serve(channel, install):
        with channel:
            if install:
                data = channel.makefile("rb").readline(1024)
                if data.split()[:2] != expected.read_bytes().split()[:2]:
                    return
                result = subprocess.run(["/bin/sh", "-c", ADD.decode()], input=data, cwd=home,
                                        env={"HOME": str(home), "PATH": "/usr/bin:/bin"}, timeout=5)
                log.append("install")
                channel.send_exit_status(result.returncode)
            else:
                with socket.socket(socket.AF_UNIX) as peer:
                    peer.connect(p.rig.d["sockets"]["workshop"])
                    threading.Thread(target=pipe, args=(peer, channel), daemon=True).start()
                    pipe(channel, peer)

    class Server(ssh.ServerInterface):
        method = None

        def get_allowed_auths(self, username):
            return "publickey,password"

        def check_auth_password(self, username, given):
            if username != user or given != password:
                log.append("refused")
                return ssh.AUTH_FAILED
            log.append("password")
            self.method = "password"
            return ssh.AUTH_SUCCESSFUL

        def check_auth_publickey(self, username, key):
            if username == user and keys.exists() and keys.read_text().split()[:2] == [key.get_name(), key.get_base64()]:
                self.method = "key"
                return ssh.AUTH_SUCCESSFUL
            return ssh.AUTH_FAILED

        def check_channel_request(self, kind, number):
            return ssh.OPEN_SUCCEEDED if kind == "session" else ssh.OPEN_FAILED_ADMINISTRATIVELY_PROHIBITED

        def check_channel_exec_request(self, channel, command):
            install = self.method == "password" and command == ADD
            if not install:
                if self.method != "key" or command != b"~/.local/bin/baude-headless connect":
                    return False
                log.append("key")
            threading.Thread(target=serve, args=(channel, install), daemon=True).start()
            return True

    def connection(t):
        with contextlib.suppress(EOFError, OSError, ssh.SSHException):
            t.add_server_key(host)
            t.start_server(server=Server())
            channels = []
            while t.is_active() and not stopped.is_set():
                c = t.accept(1)
                if c:
                    channels.append(c)

    def accept():
        while not stopped.is_set():
            try:
                sock, _ = listener.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            t = ssh.Transport(sock)
            transports.append(t)
            threading.Thread(target=connection, args=(t,), daemon=True).start()

    with tempfile.TemporaryDirectory(prefix="bb-key-") as root, socket.create_server(("127.0.0.1", 0)) as listener:
        home = pathlib.Path(root)
        keys, expected = home / ".ssh/authorized_keys", home / "expected"
        listener.settimeout(0.5)
        thread = threading.Thread(target=accept, daemon=True)
        thread.start()
        try:
            with ssh.Transport(listener.getsockname()) as client:
                try:
                    client.connect(hostkey=host, username=user, password="wrong")
                except ssh.AuthenticationException:
                    pass
                if log != ["refused"] or keys.exists():
                    raise wrong("the fixture accepted a wrong password")
            add_host(p, listener.getsockname()[1], expected, host.fingerprint, user=user)
            p.see("Add Key", 40)
            p.press("Password")
            p.sh("input text " + password)
            p.press("Add Key")
            p.see("Juniper", 60)
            if log[:4] != ["refused", "password", "install", "key"] or log.count("password") != 1:
                raise wrong(f"expected a password once and key login after it, saw {log}")
            if len(keys.read_text().strip().splitlines()) != 1 or keys.stat().st_mode & 0o077:
                raise wrong("the file should be private and contain one key")
        finally:
            stopped.set()
            thread.join(2)
            for t in transports:
                t.close()
