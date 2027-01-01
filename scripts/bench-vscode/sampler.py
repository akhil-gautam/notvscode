#!/usr/bin/env python3
"""Samples a process and everything it started: memory and processor time, from outside.

usage: sampler.py <pid> <out.jsonl>      until the process is gone

Memory is the "physical footprint", the number Activity Monitor shows as Memory. Processor time
is the sum over all processes, the ones that ended included.
"""
import ctypes
import json
import sys
import time

lib = ctypes.CDLL("/usr/lib/libproc.dylib")
FIELDS = (
    "user system idle_wkups interrupt_wkups pageins wired resident footprint start exit "
    "child_user child_system child_idle child_interrupt child_pageins child_elapsed "
    "disk_read disk_written qos_default qos_maintenance qos_background qos_utility "
    "qos_legacy qos_initiated qos_interactive billed serviced logical_writes lifetime_max "
    "instructions cycles billed_energy serviced_energy interval_max runnable"
).split()


class Usage(ctypes.Structure):
    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [(f, ctypes.c_uint64) for f in FIELDS]


class Timebase(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


timebase = Timebase()
ctypes.CDLL("/usr/lib/libSystem.dylib").mach_timebase_info(ctypes.byref(timebase))


def usage(pid):
    u = Usage()
    return u if lib.proc_pid_rusage(pid, 4, ctypes.byref(u)) == 0 else None


def tree(root):
    found, todo = [], [root]
    buffer = (ctypes.c_int * 4096)()
    while todo:
        pid = todo.pop()
        found.append(pid)
        n = lib.proc_listchildpids(pid, buffer, ctypes.sizeof(buffer))
        todo += [p for p in buffer[: max(n, 0)] if p > 0 and p not in found]
    return found


def main():
    root, out = int(sys.argv[1]), sys.argv[2]
    cpu = {}
    with open(out, "w", encoding="utf-8") as f:
        while usage(root) is not None:
            total, count = 0, 0
            for pid in tree(root):
                u = usage(pid)
                if u is None:
                    continue
                count += 1
                total += u.footprint
                cpu[pid] = (u.user + u.system) * timebase.numer / timebase.denom / 1e6
            row = {"t": time.time() * 1000, "mb": total / 1e6, "cpu_ms": sum(cpu.values()), "processes": count}
            f.write(json.dumps(row) + "\n")
            f.flush()
            time.sleep(0.1)


main()
