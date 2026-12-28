"""Measure one child in a fresh process so peak RSS cannot leak across trials."""
import json
import subprocess
import sys
import time


def windows_counters(child):
    import ctypes as c
    from ctypes import wintypes as w

    class Memory(c.Structure):
        _fields_ = [("size", w.DWORD), ("faults", w.DWORD), ("peak", c.c_size_t),
                    ("remaining", c.c_size_t * 7)]

    class Io(c.Structure):
        _fields_ = [(name, c.c_ulonglong) for name in (
            "read_operations", "write_operations", "other_operations",
            "read_bytes", "write_bytes", "other_bytes")]

    # CPython keeps the process handle open until the Popen instance is
    # released. Sample that exact process, even if its PID has been reused.
    handle = w.HANDLE(int(child._handle))
    kernel = c.WinDLL("kernel32", use_last_error=True)
    memory = Memory()
    memory.size = c.sizeof(memory)
    io = Io()
    times = [c.c_ulonglong() for _ in range(4)]
    if not kernel.GetProcessTimes(handle, *(c.byref(value) for value in times)):
        raise c.WinError(c.get_last_error())
    if not kernel.GetProcessIoCounters(handle, c.byref(io)):
        raise c.WinError(c.get_last_error())
    if not kernel.K32GetProcessMemoryInfo(handle, c.byref(memory), memory.size):
        raise c.WinError(c.get_last_error())
    # FILETIME counts 100 ns ticks. Process I/O includes non-file handles.
    return dict(max_rss_bytes=memory.peak, user_ms=times[3].value / 10000,
                system_ms=times[2].value / 10000,
                **{name: getattr(io, name) for name, _ in Io._fields_})


def posix_counters():
    import resource
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return dict(max_rss_bytes=usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024),
                user_ms=usage.ru_utime * 1000, system_ms=usage.ru_stime * 1000,
                block_inputs=usage.ru_inblock, block_outputs=usage.ru_oublock)


command = sys.argv[1:]
timeout = 180
if command and command[0].startswith("--timeout="):
    timeout = int(command.pop(0).split("=", 1)[1])
    if not 1 <= timeout <= 300:
        raise ValueError("Expected a command timeout of 1 to 300 seconds")

start = time.perf_counter_ns()
# A pipe lets communicate wait for EOF instead of polling waitpid with backoff.
with subprocess.Popen(command, stdout=subprocess.PIPE) as child:
    try:
        child.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        child.kill()
        child.wait()
        raise
    elapsed = (time.perf_counter_ns() - start) / 1e6
    if child.returncode:
        raise SystemExit(child.returncode)
    counters = windows_counters(child) if sys.platform == "win32" else posix_counters()
print(json.dumps(dict(elapsed_ms=elapsed, **counters)))
