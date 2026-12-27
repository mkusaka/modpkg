"""Measure one child in a fresh process so peak RSS cannot leak across trials."""
import json
import resource
import subprocess
import sys
import time

start = time.perf_counter_ns()
result = subprocess.run(sys.argv[1:], stdout=subprocess.DEVNULL, timeout=180)
elapsed = (time.perf_counter_ns() - start) / 1e6
if result.returncode:
    raise SystemExit(result.returncode)
usage = resource.getrusage(resource.RUSAGE_CHILDREN)
print(json.dumps({
    "elapsed_ms": elapsed,
    "max_rss_bytes": usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024),
    "user_ms": usage.ru_utime * 1000,
    "system_ms": usage.ru_stime * 1000,
    "block_inputs": usage.ru_inblock,
    "block_outputs": usage.ru_oublock,
}))
