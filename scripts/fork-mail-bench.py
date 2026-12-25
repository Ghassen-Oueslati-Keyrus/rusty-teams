#!/usr/bin/env python3
"""Fork only (docs/fork-mail.md): startup, idle memory and idle CPU of `--demo`.

Usage: scripts/fork-mail-bench.py [--bin target/release/teams] [--runs 5] [--idle 30] [--mail] [--out FILE]

Each run starts the app with --demo on a private Xvfb display with software Vulkan (lavapipe),
the same setup as scripts/headless-shot.sh, with every XDG folder in a throwaway directory.

- first paint: process start until RUSTY_TEAMS_FRAME_LOG is written, which happens on the
  first draw (`gpu ...` line in crates/app-base/src/frame_log.rs).
- idle memory: RSS and PSS of the app process (smaps_rollup) after the idle window.
- idle CPU: user + system time of the app process over the idle window, after a 15 s settle.
- idle draws: frames drawn during the idle window, from the frame log.
- scroll: 5 s of wheel scrolling over the conversation, then 5 s over the chat list. Longest gap
  between frames and longest prepaint-to-paint (UI-thread layout and paint) in that time.

The demo is never idle: a meeting timer, typing dots and a build spinner keep drawing, so idle
CPU is the cost of that scene under software rendering. Compare it only with the same method.

- --mail: after the above, with 10,000 bulk demo messages (RUSTY_TEAMS_MAIL_DEMO_BULK), opens
  Mail, waits for the list, and reports the RSS added, the longest prepaint-to-paint while it
  opens, while scrolling the message list for 5 s, and while opening 5 messages one by one.
  Before Mail opens the bulk setting does nothing, so the other numbers stay comparable.
  Also: the time from the click to the list (the app logs it once, in ms), and the longest
  frame while pressing R and typing 40 characters in the reply, against the same typing in the
  chat composer before Mail opens. `--mail-bulk 0` measures the list time on the small demo
  mailbox instead of 10,000 messages.

Compare binaries built the same way: the release profile builds incrementally, and an
incremental build lays out code by its history, which alone moves idle memory by several MB.
Build both with CARGO_INCREMENTAL=0 into a fresh target folder.

A first warm-up run is discarded. Prints the median and the range of the other runs.
Absolute times are those of software rendering; compare numbers taken with the same method.
"""

import argparse
import json
import os
import shutil
import signal
import statistics
import subprocess
import tempfile
import time

SETTLE = 15.0


def ticks(pid):
    with open(f"/proc/{pid}/stat") as stat:
        fields = stat.read().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def memory_kb(pid):
    values = {}
    with open(f"/proc/{pid}/smaps_rollup") as rollup:
        for line in rollup:
            parts = line.split()
            if parts[0] in ("Rss:", "Pss:"):
                values[parts[0][:-1].lower()] = int(parts[1])
    return values


def draws(path):
    total = 0
    if not os.path.exists(path):
        return 0
    with open(path) as log:
        for line in log:
            if line.startswith("draws "):
                total += int(line.split()[1])
    return total


def frame_lines(path):
    if not os.path.exists(path):
        return []
    with open(path) as log:
        return [line for line in log if line.startswith("draws ")]


def worst(lines):
    """Longest gap and longest prepaint-to-paint over frame log lines."""
    gap = paint = 0.0
    for line in lines:
        parts = line.split("|")
        gap = max(gap, float(parts[1].split()[2]))
        paint = max(paint, float(parts[2].split()[-2]))
    return round(gap, 1), round(paint, 2)


def scroll(display, x, y, seconds):
    environment = dict(os.environ, DISPLAY=display)
    environment.pop("WAYLAND_DISPLAY", None)
    run = lambda *arguments: subprocess.run(["xdotool", *arguments], env=environment, check=False)
    run("mousemove", str(x), str(y))
    end = time.monotonic() + seconds
    down = True
    while time.monotonic() < end:
        for _ in range(10):
            run("click", "5" if down else "4")
            time.sleep(0.02)
        down = not down


def click(display, x, y):
    environment = dict(os.environ, DISPLAY=display)
    environment.pop("WAYLAND_DISPLAY", None)
    subprocess.run(["xdotool", "mousemove", str(x), str(y), "click", "1"], env=environment, check=False)


TYPED = "the quick brown fox jumps over the lazy"


def type_text(display, text):
    environment = dict(os.environ, DISPLAY=display)
    environment.pop("WAYLAND_DISPLAY", None)
    subprocess.run(["xdotool", "type", "--delay", "60", text], env=environment, check=False)


def key(display, name):
    environment = dict(os.environ, DISPLAY=display)
    environment.pop("WAYLAND_DISPLAY", None)
    subprocess.run(["xdotool", "key", name], env=environment, check=False)


def chat_typing(display, frame_log):
    before = len(frame_lines(frame_log))
    click(display, 450, 740)  # the chat composer
    time.sleep(0.5)
    type_text(display, TYPED)
    time.sleep(0.5)
    _, paint = worst(frame_lines(frame_log)[before:])
    key(display, "ctrl+a")
    key(display, "BackSpace")
    return paint


def list_ready_ms(home):
    """From the app's diagnostics log, which `RUSTY_TEAMS_DEBUG_LOG=1` turns on."""
    found = [
        os.path.join(folder, name)
        for folder, _, names in os.walk(home)
        for name in names
        if name == "diagnostics.log"
    ]
    if not found:
        return None
    with open(found[0], errors="replace") as log:
        for line in log:
            # Only this line is read: it carries a time and nothing else.
            if "mail: list ready" in line:
                return float(line.split("list ready ")[1].split(" ms")[0])
    return None


def mail_measures(app, display, frame_log, memory_before, home):
    before = len(frame_lines(frame_log))
    click(display, 29, 322)  # Mail in the rail
    time.sleep(8)  # the bulk demo mailbox is built off the UI thread
    _, open_paint = worst(frame_lines(frame_log)[before:])
    memory = memory_kb(app.pid)
    before = len(frame_lines(frame_log))
    scroll(display, 450, 500, 5)  # message list
    time.sleep(1.2)
    _, scroll_paint = worst(frame_lines(frame_log)[before:])
    before = len(frame_lines(frame_log))
    for row in range(5):
        click(display, 450, 220 + row * 76)
        time.sleep(0.8)
    _, read_paint = worst(frame_lines(frame_log)[before:])
    before = len(frame_lines(frame_log))
    key(display, "r")  # reply to the open message
    time.sleep(0.3)
    type_text(display, TYPED)
    time.sleep(0.5)
    _, reply_paint = worst(frame_lines(frame_log)[before:])
    return {
        "mail_list_ready_ms": list_ready_ms(home),
        "mail_reply_typing_max_paint_ms": reply_paint,
        "mail_added_rss_mb": round((memory["rss"] - memory_before["rss"]) / 1024, 1),
        "mail_open_max_paint_ms": open_paint,
        "mail_scroll_max_paint_ms": scroll_paint,
        "mail_read_max_paint_ms": read_paint,
    }


def one_run(binary, idle, display, mail=False, bulk=10000):
    home = tempfile.mkdtemp(prefix="fork-mail-bench-")
    frame_log = os.path.join(home, "frames.log")
    environment = dict(os.environ)
    environment.pop("WAYLAND_DISPLAY", None)
    environment.update(
        DISPLAY=display,
        VK_ICD_FILENAMES="/usr/share/vulkan/icd.d/lvp_icd.json",
        RUSTY_TEAMS_FRAME_LOG=frame_log,
        XDG_CONFIG_HOME=os.path.join(home, "config"),
        XDG_DATA_HOME=os.path.join(home, "data"),
        XDG_STATE_HOME=os.path.join(home, "state"),
        XDG_CACHE_HOME=os.path.join(home, "cache"),
    )
    if mail:
        environment["RUSTY_TEAMS_MAIL_DEMO_BULK"] = str(bulk)
        environment["RUSTY_TEAMS_DEBUG_LOG"] = "1"
    # The whole binary in the page cache first: the kernel maps cached pages around each code
    # fault, so a partly cached binary shows less resident memory than a fully cached one.
    subprocess.run(["cat", binary], stdout=subprocess.DEVNULL, check=False)
    errors = open(os.path.join(home, "stderr.log"), "w")
    started = time.monotonic()
    app = subprocess.Popen(
        [binary, "--demo"],
        env=environment,
        stdout=subprocess.DEVNULL,
        stderr=errors,
    )
    try:
        first_paint = None
        while time.monotonic() - started < 60:
            if os.path.exists(frame_log):
                first_paint = (time.monotonic() - started) * 1000
                break
            if app.poll() is not None:
                raise RuntimeError(f"app exited with {app.returncode}")
            time.sleep(0.0005)
        if first_paint is None:
            raise RuntimeError("no first paint within 60 s")
        time.sleep(SETTLE)
        hertz = os.sysconf("SC_CLK_TCK")
        draws_before, ticks_before = draws(frame_log), ticks(app.pid)
        time.sleep(idle)
        if app.poll() is not None:
            raise RuntimeError(f"app exited with {app.returncode} during the idle window")
        cpu = (ticks(app.pid) - ticks_before) / hertz / idle * 100
        idle_draws = draws(frame_log) - draws_before
        memory = memory_kb(app.pid)
        before = len(frame_lines(frame_log))
        scroll(display, 820, 400, 5)  # conversation
        scroll(display, 230, 500, 5)  # chat list
        time.sleep(1.2)
        scroll_gap, scroll_paint = worst(frame_lines(frame_log)[before:])
        extra = {}
        if mail:
            extra["chat_typing_max_paint_ms"] = chat_typing(display, frame_log)
            extra.update(mail_measures(app, display, frame_log, memory, home))
        return {
            **extra,
            "scroll_longest_gap_ms": scroll_gap,
            "scroll_max_paint_ms": scroll_paint,
            "first_paint_ms": round(first_paint, 1),
            "idle_cpu_percent": round(cpu, 2),
            "idle_draws": idle_draws,
            "rss_mb": round(memory["rss"] / 1024, 1),
            "pss_mb": round(memory["pss"] / 1024, 1),
        }
    except (RuntimeError, ProcessLookupError, FileNotFoundError) as error:
        app.poll()
        errors.flush()
        # Only panic lines: the rest of stderr can carry local tokens (the demo MCP endpoint).
        with open(os.path.join(home, "stderr.log")) as log:
            panics = [line.strip()[:300] for line in log if "panicked" in line]
        return {"failed": str(error), "exit": app.returncode, "panics": panics}
    finally:
        app.send_signal(signal.SIGTERM)
        try:
            app.wait(10)
        except subprocess.TimeoutExpired:
            app.kill()
            app.wait()
        errors.close()
        shutil.rmtree(home, ignore_errors=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin", default="target/release/teams")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--idle", type=float, default=30.0)
    parser.add_argument("--mail", action="store_true")
    parser.add_argument("--mail-bulk", type=int, default=10000)
    parser.add_argument("--out")
    arguments = parser.parse_args()

    display_number = 100 + os.getpid() % 800
    display = f":{display_number}"
    xvfb = subprocess.Popen(
        ["Xvfb", display, "-screen", "0", "1280x800x24", "-nolisten", "tcp"],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        time.sleep(1)
        one_run(arguments.bin, 5, display)
        runs = [
            one_run(arguments.bin, arguments.idle, display, arguments.mail, arguments.mail_bulk)
            for _ in range(arguments.runs)
        ]
    finally:
        xvfb.terminate()
        xvfb.wait()

    good = [run for run in runs if "failed" not in run]
    summary = {"failed_runs": len(runs) - len(good)}
    for key in (good[0] if good else {}):
        values = [run[key] for run in good]
        summary[key] = {"median": statistics.median(values), "min": min(values), "max": max(values)}
    report = {"binary": arguments.bin, "runs": runs, "summary": summary}
    text = json.dumps(report, indent=2)
    print(text)
    if arguments.out:
        with open(arguments.out, "w") as out:
            out.write(text + "\n")


if __name__ == "__main__":
    main()
