"""Loopback-only SSH fixture for the ignored managed-credential test."""
import socket
import sys
import threading

import paramiko


class Fixture(paramiko.ServerInterface):
    def __init__(self, public_key, username):
        self.public_key = public_key
        self.username = username
        self.executed = threading.Event()

    def get_allowed_auths(self, username):
        return "publickey"

    def check_auth_publickey(self, username, key):
        if username == self.username and key.get_base64() == self.public_key:
            return paramiko.AUTH_SUCCESSFUL
        return paramiko.AUTH_FAILED

    def check_channel_request(self, kind, chanid):
        return (
            paramiko.OPEN_SUCCEEDED
            if kind == "session"
            else paramiko.OPEN_FAILED_ADMINISTRATIVELY_PROHIBITED
        )

    def check_channel_exec_request(self, channel, command):
        if command != b"fixture-check":
            return False
        self.executed.set()
        return True


with open(sys.argv[1], encoding="utf-8") as key_file:
    fixture = Fixture(key_file.read().split()[1], sys.argv[2])
with socket.socket() as listener:
    listener.bind(("127.0.0.1", 0))
    listener.listen(1)
    listener.settimeout(10)
    server_key = paramiko.RSAKey.generate(2048)
    print(listener.getsockname()[1], server_key.get_name(), server_key.get_base64(), flush=True)
    connection, _ = listener.accept()
    with paramiko.Transport(connection) as transport:
        transport.add_server_key(server_key)
        transport.start_server(server=fixture)
        channel = transport.accept(8)
        if channel is None or not fixture.executed.wait(5):
            sys.exit(1)
        channel.sendall(b"managed-ssh-ok\n")
        channel.send_exit_status(0)
        channel.shutdown_write()
        channel.close()
