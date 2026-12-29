# Load test with injected delay

Simulates a slow disk without touching the machine's disk (no cgroup I/O cap):
an LD_PRELOAD library adds a delay to fsync, reads and writes of only the files
of the throwaway instance (in tmpfs), once the flag file is created.

    gcc -shared -fPIC -O2 -o /tmp/fi.so fi.c -ldl
    cargo build --release --examples -p arcula-core   # synth example (fictional base)
    python3 -I load_inj.py <arcula binary folder> <synth example> --fsync-ms 3000 --read-ms 100 --seconds 90 --janitor

JSON output: max watchdog heartbeat gap (>30 s = it would be killed), /healthz failures,
accepted writes lost, refused writes but still written (falsely announced), "unknown result" responses.
