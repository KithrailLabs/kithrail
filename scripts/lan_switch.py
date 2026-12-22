"""Three private Unix streams, one Ethernet segment and no host uplink."""
import select
import socket
import threading

from verify_peer_os import check


def mac(index):
    return f"52:54:00:36:19:{index:02x}"


class Switch:
    """Forward complete QEMU stream frames. Retain counts, never a packet log."""
    def __init__(self, tmp):
        self.listeners = []
        self.ports = []
        self.lock = threading.Lock()
        self.stop = threading.Event()
        self.worker = None
        self.failed = None
        self.isolated = None
        self.addresses = [bytes.fromhex(mac(i).replace(":", "")) for i in range(3)]
        self.incoming = self.outgoing = self.start_drops = self.outages = 0
        try:
            for index in range(3):
                listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.listeners.append(listener)
                listener.settimeout(5)
                listener.bind(str(tmp / f"link{index}"))
                listener.listen(1)
        except BaseException:
            self.close()
            raise

    def start(self):
        for listener in self.listeners:
            port, _ = listener.accept()
            self.ports.append(port)
            port.settimeout(5)
            listener.close()
        self.worker = threading.Thread(target=self._forward, daemon=True)
        self.worker.start()

    def _forward(self):
        pending = [bytearray() for _ in self.ports]
        try:
            while not self.stop.is_set():
                for port in select.select(self.ports, [], [], .2)[0]:
                    data = port.recv(65536)
                    check(data, "A private Ethernet port closed early")
                    source = self.ports.index(port)
                    buffer = pending[source]
                    buffer.extend(data)
                    # SOCK_STREAM may split a frame or combine several.
                    while len(buffer) >= 4:
                        size = int.from_bytes(buffer[:4], "big")
                        check(14 <= size <= 65536, "Invalid virtual Ethernet frame length")
                        end = 4 + size
                        if len(buffer) < end:
                            break
                        self._route(source, bytes(buffer[:end]))
                        del buffer[:end]
        except Exception as error:
            self.failed = error

    def _route(self, source, frame):
        dst = frame[4:10]
        group = dst[0] & 1
        # Match the fixed MACs, so unrelated unicast traffic never counts
        # towards the isolated node's drop totals.
        with self.lock:
            if source == self.isolated:
                self.outgoing += 1
                return
            for index, port in enumerate(self.ports):
                if index != source and (group or dst == self.addresses[index]):
                    if index == self.isolated:
                        self.incoming += 1
                    else:
                        port.sendall(frame)

    def _healthy(self):
        if self.failed is not None:
            raise RuntimeError("Private Ethernet switch failed") from self.failed
        check(self.worker is not None and self.worker.is_alive(), "Private switch is offline")

    def link(self, index, enabled):
        with self.lock:
            self._healthy()
            check(index in range(3), "Invalid Ethernet port")
            if not enabled:
                check(self.isolated is None, "An Ethernet port is already isolated")
                self.start_drops = self.incoming + self.outgoing
                self.isolated = index
            else:
                check(self.isolated == index, "Wrong Ethernet port")
                check(self.incoming + self.outgoing > self.start_drops,
                      "No traffic hit the partition during the outage")
                self.isolated = None
                self.outages += 1

    def result(self):
        with self.lock:
            self._healthy()
            check(self.isolated is None, "A partition is still active")
            return dict(partitions=self.outages, incoming_drops=self.incoming, outgoing_drops=self.outgoing)

    def close(self):
        self.stop.set()
        if self.worker and self.worker.is_alive():
            self.worker.join(timeout=6)
        for port in self.ports + self.listeners:
            port.close()
