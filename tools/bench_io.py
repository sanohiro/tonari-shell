"""Read bounded benchmark markers and clean up private sample processes."""
from contextlib import contextmanager
import os
import re
import select
import signal
import subprocess
import sys
import time


class MeasuredProcess(subprocess.Popen):
    """Keep communicate() and its pipe/timeout semantics; collect rusage at reap."""
    peak_kib = None

    def poll(self):
        # Popen.poll's separate waitpid path would consume the rusage.
        try:
            return self.wait(timeout=0)
        except subprocess.TimeoutExpired:
            return None

    def _try_wait(self, wait_flags):
        try:
            pid, status, usage = os.wait4(self.pid, wait_flags)
        except ChildProcessError:
            return self.pid, 0  # Same convention as Popen when already reaped.
        if pid:
            self.peak_kib = usage.ru_maxrss // (1024 if sys.platform == "darwin" else 1)
        return pid, status


# Benchmarks wait for visible command text as well as raw terminal protocol
# markers. Only strip the editor's syntax SGR, preserving the hint and cursor.
_SYNTAX = re.compile(rb"\x1b\[(?:0;(?:3[12356]|90|4|4;36)|39;24|4|24)m")


def read_until(fd, marker, initial=b"", *, timeout=10):
    output = bytearray(initial)
    deadline = time.monotonic() + timeout
    search_from = 0
    while True:
        if output.find(marker, search_from) >= 0:
            return output
        # An earlier read can contain the whole next marker. Include the
        # boundary of the last read for a marker split across syntax SGR.
        start = max(0, search_from - 20 * len(marker) - 32)
        if output.find(b"\x1b[", start) >= 0 and marker in _SYNTAX.sub(b"", output[start:]):
            return _SYNTAX.sub(b"", output)
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([fd], [], [], remaining)[0]:
            raise TimeoutError(f"waiting for {marker!r}: {output[-120:]!r}")
        data = os.read(fd, 4096)
        if not data:
            raise EOFError(marker)
        search_from = max(0, len(output) - len(marker) + 1)
        output.extend(data)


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
