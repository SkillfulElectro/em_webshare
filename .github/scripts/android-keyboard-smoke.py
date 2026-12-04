"""Drive the signed APK on Android 12 and check the IME editor handshake.

OCR is only used to find buttons, because egui draws its own widgets and
Android's view hierarchy exposes no bounds for them. Every assertion is made
against Android's own input-method state.
"""

import csv
import io
import re
import subprocess
import sys
import time

PACKAGE = "com.FC.EmWebShare"


def screen_size():
    """Use the emulator's own display size; a forced size can differ from the
    AVD and put taps in the wrong place."""
    out = adb("shell", "wm", "size").decode()
    match = re.search(r"(\d+)x(\d+)", out.splitlines()[-1])
    if not match:
        raise AssertionError(f"cannot read screen size: {out!r}")
    return int(match.group(1)), int(match.group(2))


def adb(*args, check=True):
    return subprocess.run(
        ["adb", *args], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        check=check, timeout=90,
    ).stdout


def screenshot(name):
    data = adb("exec-out", "screencap", "-p")
    with open(f"keyboard-smoke-{name}.png", "wb") as file:
        file.write(data)
    return data


def words():
    tsv = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", "11", "tsv"],
        input=screenshot("screen"), stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, check=True, timeout=30,
    ).stdout.decode()
    return [row for row in csv.DictReader(io.StringIO(tsv), delimiter="\t") if row["text"].strip()]


def tap_text(pattern, below=0, tries=10):
    for _ in range(tries):
        found = words()
        for word in found:
            if int(word["top"]) + int(word["height"]) < below:
                continue
            if not re.search(pattern, word["text"], re.I):
                continue
            x = int(word["left"]) + int(word["width"]) // 2
            y = int(word["top"]) + int(word["height"]) // 2
            print(f"tap {word['text']!r} at {x},{y}", flush=True)
            adb("shell", "input", "tap", str(x), str(y))
            return
        time.sleep(0.5)
    raise AssertionError(f"no {pattern!r} on screen: {[w['text'] for w in found]}\n")


def input_state():
    return adb("shell", "dumpsys", "input_method").decode(errors="replace")


def wait_for(predicate, description, seconds=12):
    started = time.monotonic()
    while time.monotonic() - started < seconds:
        state = input_state()
        if predicate(state):
            print(f"{description} after {time.monotonic() - started:.2f}s", flush=True)
            return state
        time.sleep(0.25)
    screenshot("failure")
    raise AssertionError(f"{description} never happened\n{state[-4000:]}")


def serving_our_editor(state):
    # Android 12 prints the served view on the client, and the text-box
    # attribute as a section header ("mCurrentTextBoxAttribute:") or as
    # "mCurrentTextBoxAttribute: null" when no editor is active.
    return bool(re.search(r"mServedView=\S*ShareActivity", state)) and \
        "mCurrentTextBoxAttribute: null" not in state and \
        "mCurrentTextBoxAttribute:" in state


def shown(state, visible):
    return bool(re.search(rf"\bmInputShown={str(visible).lower()}\b", state))


def main(apk):
    adb("shell", "settings", "put", "secure", "show_ime_with_hard_keyboard", "1")
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    adb("shell", "wm", "dismiss-keyguard")
    adb("install", "-r", apk)
    launch = adb("shell", "am", "start", "-W", "-n", f"{PACKAGE}/.ShareActivity", check=False)
    if b"Status: ok" not in launch:
        raise AssertionError(launch.decode(errors="replace"))
    time.sleep(4)
    width, height = screen_size()
    print(f"screen {width}x{height}", flush=True)

    # The navigation bar sits at the bottom; "Connect" is the third tab.
    tap_text(r"^connect$", below=height // 2)
    # The address field shows a hint such as https://192.168.1.10:8000.
    tap_text(r"192[.:]168|https")
    state = wait_for(lambda s: shown(s, True), "keyboard opens on first tap")
    wait_for(serving_our_editor, "Android serves the egui editor")

    # Typing must reach egui exactly once. OCR reads the painted field because
    # egui widgets are not in Android's view hierarchy.
    adb("shell", "input", "text", "keyboardprobe")
    time.sleep(1.5)
    typed = screenshot("typed")
    tsv = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", "11", "tsv"],
        input=typed, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        check=True, timeout=30,
    ).stdout.decode()
    text = " ".join(row["text"] for row in csv.DictReader(io.StringIO(tsv), delimiter="\t"))
    occurrences = text.lower().count("keyboardprobe")
    if occurrences != 1:
        raise AssertionError(f"expected one typed copy on screen, found {occurrences}: {text!r}")
    print("typing reaches the field once", flush=True)

    # Back closes the keyboard but keeps the app alive.
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    wait_for(lambda s: shown(s, False), "Back closes the keyboard")

    # The reported regression: tapping again must reopen the keyboard.
    tap_text(r"192[.:]168|https")
    wait_for(lambda s: shown(s, True), "keyboard reopens on the same field")

    # Tapping empty space must drop focus and close the keyboard.
    adb("shell", "input", "tap", str(width // 2), str(height // 6))
    wait_for(lambda s: shown(s, False), "tapping outside closes the keyboard")

    # And the field must still work afterwards.
    tap_text(r"192[.:]168|https")
    wait_for(lambda s: shown(s, True), "keyboard opens after an outside tap")
    print("Android 12 keyboard and focus checks passed", flush=True)


if __name__ == "__main__":
    try:
        main(sys.argv[1])
    except Exception:
        with open("keyboard-smoke.log", "w") as file:
            file.write(adb("logcat", "-d", "-t", "400",
                           "AndroidRuntime:E", "InputMethodManager:W",
                           "InputMethodManagerService:W", "RustStdoutStderr:V", "*:S",
                           check=False).decode(errors="replace"))
        raise
