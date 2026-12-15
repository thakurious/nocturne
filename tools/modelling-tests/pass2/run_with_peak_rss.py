"""Run a command and report wall time + peak RSS of the command and its children, using
resource.getrusage(RUSAGE_CHILDREN) -- a substitute for `/usr/bin/time -v`, which is not installed
on this machine. Peak RSS is in KB on Linux (ru_maxrss).

Usage: python3 run_with_peak_rss.py -- <command> [args...]
"""
import json
import resource
import subprocess
import sys
import time

if __name__ == "__main__":
    args = sys.argv[1:]
    if args and args[0] == "--":
        args = args[1:]
    t0 = time.time()
    proc = subprocess.run(args)
    t1 = time.time()
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    report = {
        "command": args,
        "returncode": proc.returncode,
        "wall_time_s": t1 - t0,
        "peak_rss_kb": usage.ru_maxrss,
        "peak_rss_gb": usage.ru_maxrss / 1024 / 1024,
        "user_time_s": usage.ru_utime,
        "system_time_s": usage.ru_stime,
    }
    print("RUN_WITH_PEAK_RSS_REPORT: " + json.dumps(report))
    sys.exit(proc.returncode)
