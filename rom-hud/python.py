#!/usr/bin/env python3
import os, random, time

ROOT = "/tmp/mock-rom"
OUT = f"{ROOT}/src/out"
LOG = f"{ROOT}/diagnostics/build.log"
MEM_LOG = f"{ROOT}/diagnostics/mem.log"
STATUS = f"{ROOT}/status"
PREV = "/tmp/mock-prev-total"

os.makedirs(f"{OUT}/soong", exist_ok=True)
os.makedirs(f"{OUT}/target/product/blossom", exist_ok=True)
os.makedirs(f"{ROOT}/diagnostics", exist_ok=True)

with open(f"{OUT}/soong/soong.bliss_blossom.variables", "w") as f:
    f.write('{\n  "Platform_version_name": "17.0"\n}\n')
with open(PREV, "w") as f:
    f.write("17520\n")  # 4h 52m from stage 1
if os.path.exists(STATUS):
    os.remove(STATUS)

def varint(n: int) -> bytes:
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)

def write_pb(total: int, current: int):
    payload = b"\x08" + varint(total) + b"\x10" + varint(current)
    tmp = f"{OUT}/build_progress.pb.tmp"
    with open(tmp, "wb") as f:
        f.write(payload)
    os.replace(tmp, f"{OUT}/build_progress.pb")

def write_mem(avail=1468, swapfree=51200, swaptot=64392, psi=14, top="soong_build:9738MB", kill=False):
    with open(MEM_LOG, "a") as m:
        m.write(f"06:01:45 avail={avail}MB swapfree={swapfree}MB/{swaptot}MB psi_full={psi} top={top}\n")
        if kill:
            m.write("!!! KILLING clang++ (pid=41201 rss=4210MB) avail=84MB psi_full=68\n")

if os.path.exists(MEM_LOG):
    os.remove(MEM_LOG)

with open(LOG, "w") as log:
    log.write("[stage] build time remaining: 272 minutes\n")
    log.write("[stage] build cgroup /sys/fs/cgroup/blossombuild memory.high=12483M\n")
    log.write("Starting ninja...\n")
    log.write("ninja: SISO_EXPERIMENTS=fallback-on-exec-error enabled\n")
    log.flush()

    # Phase 1: Soong analysis (296 steps - must NOT show as BUILD %)
    print("Phase 1: Soong analysis...")
    for step in range(40, 297, 48):
        write_pb(296, step)
        write_mem(avail=920, swapfree=120, swaptot=64392, psi=21, top="soong_build:10240MB")
        pct = int(step * 100 / 296)
        log.write(f"[{pct:3d}% {step}/296] analyzing Android.bp files and generating ninja file at out/soong/build.bliss_blossom.ninja\n")
        log.flush()
        time.sleep(0.8)

    # Phase 2: Real compile (with Siso total pruning + memory stall warning)
    print("Phase 2: Compiling...")
    UNITS = [
        "//system/core/libprocessgroup/setup:libprocessgroup_setup clang++ cgroup_map_write.cpp",
        "//frameworks/native/libs/gui:libgui clang++ BLASTBufferQueue.cpp",
        "//art/runtime:libart clang++ jit_code_cache.cc",
        "//packages/modules/Connectivity/service:service-connectivity javac BpfNetMaps.java",
        "//hardware/mediatek/audio:audio.primary.mt6765 clang++ AudioALSAStreamOut.cpp",
    ]
    total = 172970
    current = 41
    log.write(f"[diag] first compile line: [  0% {current}/{total}] {UNITS[0]}\n")
    log.flush()

    for tick in range(120):
        current = min(total, current + random.randint(80, 220))
        if tick % 10 == 0 and total > current + 5000:
            total -= random.randint(20, 120)  # simulate Siso pruning
        pct = int(current * 100 / total)
        write_pb(total, current)
        write_mem(avail=2100, swapfree=14200, swaptot=20480, psi=random.randint(4, 28), top="siso:5120MB")
        log.write(f"[{pct:3d}% {current}/{total}] {random.choice(UNITS)}\n")
        if tick == 15:
            log.write("E1219 03:52:50.586889   41642 trace_sys_linux.go:89] memory stall 515.184ms/s\n")
        log.flush()
        time.sleep(0.5)
