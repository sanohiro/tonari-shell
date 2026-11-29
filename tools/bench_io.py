"""Read bounded benchmark markers and clean up private sample processes."""
from contextlib import contextmanager
import os
import select
import signal
import subprocess
import time


def read_until(fd, marker, initial=b"", *, timeout=10):
    output = bytearray(initial)
    deadline = time.monotonic() + timeout
    search_from = 0
    while output.find(marker, search_from) < 0:
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([fd], [], [], remaining)[0]:
            raise TimeoutError(f"waiting for {marker!r}: {output[-120:]!r}")
        data = os.read(fd, 4096)
        if not data:
            raise EOFError(marker)
        search_from = max(0, len(output) - len(marker) + 1)
        output.extend(data)
    return output


def expect_line(pipe, marker, timeout=10):
    observed = read_until(pipe.fileno(), b"\n", timeout=timeout)
    if observed != marker:
        raise ValueError(f"expected {marker!r}, received {observed!r}")


def stop_group(proc):
    # Darwin may report EPERM if the only remaining group members are zombies.
    # Reap the leader first, but still signal any surviving fixture children.
    proc.poll()
    for _ in range(2):
        try:
            os.killpg(proc.pid, signal.SIGKILL)
            return
        except ProcessLookupError:
            return
        except PermissionError as error:
            try:
                proc.wait(timeout=.1)
            except subprocess.TimeoutExpired:
                raise error
            # The leader could have exited between poll() and killpg().


@contextmanager
def sample_process(args, **kwargs):
    with subprocess.Popen(args, start_new_session=True, **kwargs) as proc:
        try:
            yield proc
        finally:
            stop_group(proc)
