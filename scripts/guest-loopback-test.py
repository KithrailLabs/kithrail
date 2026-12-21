"""Guest-only probe for local multiplayer. No packets leave the VM."""
import errno
import os
import socket


def check():
    assert os.geteuid()==1000
    assert os.listdir("/sys/class/net")==["lo"]
    assert socket.gethostbyname("localhost")=="127.0.0.1"
    with socket.socket(socket.AF_INET,socket.SOCK_STREAM) as server:
        server.bind(("127.0.0.1",0))
        server.listen(1)
        server.settimeout(3)
        address=server.getsockname()
        child=os.fork()
        if child==0:
            result=1
            try:
                conn,peer=server.accept()
                with conn:
                    assert peer[0]=="127.0.0.1"
                    conn.sendall(b"local")
                result=0
            finally:
                os._exit(result)
        try:
            with socket.create_connection(address,3) as client:
                assert client.recv(5,socket.MSG_WAITALL)==b"local"
        finally:
            _,status=os.waitpid(child,0)
        assert os.waitstatus_to_exitcode(status)==0
    # UDP connect performs a local route lookup. Send no datagram.
    with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as udp:
        assert udp.connect_ex(("192.0.2.1",443))==errno.ENETUNREACH
    print("Private guest loopback verified")


if __name__=="__main__":
    check()
