#!/usr/bin/env python3
"""Cargo `RUSTC_WRAPPER` for the Cargo probe: record each rustc call, then run it.

Each row holds the arguments, working directory and the environment variables
Cargo set or changed relative to the ambient environment the probe recorded
before starting Cargo. The pinned rustc then runs unchanged.
"""
import fcntl
import json
import os
import sys


def main():
    log = os.environ['RUSTGM_CARGO_PROBE_LOG']
    with open(os.environ['RUSTGM_CARGO_PROBE_AMBIENT'], encoding='utf-8') as stream:
        ambient = json.load(stream)
    environment = {key: value for key, value in os.environ.items()
                   if ambient.get(key) != value and not key.startswith('RUSTGM_CARGO_PROBE_')}
    row = {'argv': sys.argv[1:], 'cwd': os.getcwd(), 'env': environment}
    with open(log, 'a', encoding='utf-8') as stream:
        fcntl.flock(stream, fcntl.LOCK_EX)
        stream.write(json.dumps(row) + '\n')
    os.execv(sys.argv[1], sys.argv[1:])


if __name__ == '__main__':
    main()
