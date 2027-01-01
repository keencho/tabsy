"""Tabsy 끝까지 돌리는 테스트 (개발판 + 가짜 claude + 테스트용 홈).

실행 (native 폴더에서):
    cargo build -p ssm-gui && cargo build -p ssm-core --example fake_claude
    set PYTHONIOENCODING=utf-8
    py -3 scripts/e2e/e2e.py <빈 작업 폴더> [시나리오 이름 ...]
    py -3 scripts/e2e/e2e2.py <빈 작업 폴더> [시나리오 이름 ...]

실제 사용자 파일·claude 는 건드리지 않는다:
- TABSY_TEST_HOME 으로 홈을 임시 폴더로, PATH 에서 실제 ~/.local/bin 을 빼고 가짜 claude 를 맨 앞에
- 지금 셸이 Tabsy pane 안이라 물려받은 TABSY_HOOK_PORT/TABSY_PANE 은 지움
"""
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import time
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]  # native 폴더
TABSY = ROOT / "target" / "debug" / "tabsy.exe"
FAKE = ROOT / "target" / "debug" / "examples" / "fake_claude.exe"
BASE = Path(sys.argv[1])
ONLY = sys.argv[2:] or None

results = []


class Fail(Exception):
    pass


def check(cond, msg):
    if not cond:
        raise Fail(msg)


# ───────── 준비 ─────────

def make_home(name, sessions, versions=True, exe=True):
    home = BASE / name
    if home.exists():
        shutil.rmtree(home, ignore_errors=True)
    bin_dir = home / ".local" / "bin"
    ver_dir = home / ".local" / "share" / "claude" / "versions"
    bin_dir.mkdir(parents=True)
    if versions:
        ver_dir.mkdir(parents=True)
        shutil.copy(FAKE, ver_dir / "2.1.333")
    if exe:
        shutil.copy(FAKE, bin_dir / "claude.exe")
    proj = home / "proj"
    proj.mkdir()
    folder = home / ".claude" / "projects" / "C--proj"
    folder.mkdir(parents=True)
    for sid in sessions:
        line = {"type": "user", "message": {"role": "user", "content": f"hello {sid[:4]}"}, "cwd": str(proj), "sessionId": sid, "timestamp": "2026-12-01T00:00:00Z"}
        (folder / f"{sid}.jsonl").write_text(json.dumps(line) + "\n", encoding="utf-8")
    (home / ".simple-claude-manager").mkdir()
    return home


def entry(home, sid, title=None):
    return {"terminal_id": f"old-{sid[:8]}", "session_id": sid, "cwd": str(home / "proj"), "args": ["--allow-dangerously-skip-permissions"], "env": {}, "title": title or f"t-{sid[:4]}", "account_name": "default", "started_at": ""}


def tab(home, sids, ratios=None, focused=0, zoomed=None, broadcast=False):
    return {"panes": [entry(home, s) for s in sids], "ratios": ratios or [1.0 / len(sids)] * len(sids), "focused": focused, "zoomed": zoomed, "broadcast": broadcast}


def write_layout(home, windows):
    app = home / ".simple-claude-manager"
    (app / "open-layout-dev.json").write_text(json.dumps({"version": 1, "windows": windows}, ensure_ascii=False), encoding="utf-8")
    flat = [p for w in windows for t in w["tabs"] for p in t["panes"]]
    (app / "open-sessions-dev.json").write_text(json.dumps(flat), encoding="utf-8")


def read_layout(home):
    return json.loads((home / ".simple-claude-manager" / "open-layout-dev.json").read_text(encoding="utf-8"))


def read_legacy(home):
    return json.loads((home / ".simple-claude-manager" / "open-sessions-dev.json").read_text(encoding="utf-8"))


def age(p, secs):
    t = time.time() - secs
    os.utime(p, (t, t))


# ───────── 앱 ─────────

class App:
    def __init__(self, home, port, extra_env=None):
        self.home, self.port = home, port
        env = {k: v for k, v in os.environ.items() if not (k.startswith("TABSY_") or k.startswith("CLAUDE_CODE_") or k in ("CLAUDECODE", "DISABLE_AUTOUPDATER", "DISABLE_UPDATES"))}
        real_bin = str(Path.home() / ".local" / "bin").lower()
        path = [p for p in env.get("PATH", "").split(os.pathsep) if p and p.rstrip("\\").lower() != real_bin]
        env["PATH"] = os.pathsep.join([str(home / ".local" / "bin")] + path)
        env["TABSY_TEST_HOME"] = str(home)
        env["TABSY_FAKE_LOG"] = str(home / "fake.log")
        env["TABSY_TEST_MIN_EXE_BYTES"] = "1000"
        env.setdefault("TABSY_FAKE_UPDATE_MS", "1500")
        env.update(extra_env or {})
        self.proc = subprocess.Popen([str(TABSY), "--dev-offscreen", f"--dev-control={port}"], env=env, cwd=str(home))
        deadline = time.time() + 40
        while time.time() < deadline:
            try:
                socket.create_connection(("127.0.0.1", port), timeout=0.5).close()
                return
            except OSError:
                time.sleep(0.2)
        raise Fail("앱 조종 통로가 열리지 않음")

    def cmd(self, line, timeout=15):
        with socket.create_connection(("127.0.0.1", self.port), timeout=timeout) as s:
            s.sendall((line + "\n").encode("utf-8"))
            buf = b""
            while not buf.endswith(b"\n"):
                chunk = s.recv(65536)
                if not chunk:
                    break
                buf += chunk
        return buf.decode("utf-8").strip()

    def state(self):
        return json.loads(self.cmd("state"))

    def wait(self, cond, what, timeout=60):
        deadline = time.time() + timeout
        last = None
        while time.time() < deadline:
            last = self.state()
            if cond(last):
                return last
            time.sleep(0.3)
        raise Fail(f"시간 초과: {what}\n마지막 상태: {json.dumps(last, ensure_ascii=False)[:1500]}")

    def wait_all_started(self, timeout=60):
        """모든 pane 이 실행됐고, 각 pane 의 가짜 claude 가 시작 기록까지 남겼을 때 (앱 상태와 로그 쓰기 사이 틈 때문)"""
        def done(st):
            if not (st["waiting"] == 0 and st["bin"] in ("Ready",)):
                return False
            panes = [p for w in st["windows"] for t in w["tabs"] for p in t["panes"] if not p["exited"]]
            if any(p["idle"] for p in panes):
                return False
            logged = {e["pid"] for e in fake_log(self.home) if e["kind"] == "session-start"}
            return all(p["pid"] in logged for p in panes)
        return self.wait(done, "모든 pane 실행", timeout)

    def quit(self):
        try:
            self.cmd("quit", timeout=5)
        except OSError:
            pass
        try:
            self.proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            raise Fail("quit 뒤에도 앱이 안 끝남")

    def kill(self):
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()


def fake_log(home):
    p = home / "fake.log"
    if not p.exists():
        return []
    return [json.loads(l) for l in p.read_text(encoding="utf-8").splitlines() if l.strip()]


def sids_of(st):
    """창 → 탭 → pane 세션 id"""
    return [[[p["sid"] for p in t["panes"]] for t in w["tabs"]] for w in st["windows"]]


def layout_sids(l):
    return [[[p["session_id"] for p in t["panes"]] for t in w["tabs"]] for w in l["windows"]]


def kill_pane_processes(st):
    pass


# ───────── 시나리오 ─────────

S = [str(uuid.UUID(int=i + 1)) for i in range(10)]  # 고정 id (보기 쉽게)
NAMES = {s: f"s{i + 1}" for i, s in enumerate(S)}


def nm(x):
    if isinstance(x, list):
        return [nm(y) for y in x]
    return NAMES.get(x, x)


def scenario(fn):
    if ONLY and fn.__name__ not in ONLY:
        return fn
    t0 = time.time()
    try:
        fn()
        results.append((fn.__name__, "통과", time.time() - t0, ""))
    except Exception as e:  # noqa
        results.append((fn.__name__, "실패", time.time() - t0, f"{type(e).__name__}: {e}"))
    return fn


PORT = [47310]


def port():
    PORT[0] += 1
    return PORT[0]


@scenario
def t1_restore_in_order_after_update():
    """복원: 업데이트가 한 번만, 세션보다 먼저 / 왼쪽 탭부터 하나씩 / 자동 업데이트 끔 / 배치 그대로 / 찌꺼기 정리"""
    h = make_home("t1", S[:6])  # S[6] 은 대화 파일 없음
    old = h / ".local" / "bin" / "claude.exe.old.111.222"
    fresh = h / ".local" / "bin" / "claude.exe.new.333.444.abc"
    shutil.copy(FAKE, old)
    shutil.copy(FAKE, fresh)
    age(old, 3600)
    write_layout(h, [
        {"is_main": True, "bounds": None, "maximized": False, "active_tab": 1, "tabs": [
            tab(h, [S[0], S[6]], [0.5, 0.5]),  # 대화 파일 없는 S[6] 은 빠짐
            tab(h, [S[1], S[2]], [0.3, 0.7], focused=1),
            tab(h, [S[3]]),
        ]},
        {"is_main": False, "bounds": [100, 100, 900, 600], "maximized": False, "active_tab": 1, "tabs": [tab(h, [S[4]]), tab(h, [S[5]])]},
    ])
    app = App(h, port())
    try:
        st = app.wait_all_started()
        log = fake_log(h)
        ups = [e for e in log if e["kind"] == "update-start"]
        upe = [e for e in log if e["kind"] == "update-end"]
        starts = [e for e in log if e["kind"] == "session-start"]
        hooks = [e for e in log if e["kind"] == "hook-sent"]
        check(len(ups) == 1 and len(upe) == 1, f"update 는 한 번만: {len(ups)}")
        check(starts and starts[0]["t"] >= upe[0]["t"], "업데이트가 끝나기 전에 세션이 뜸")
        check(nm([e["sid"] for e in starts]) == ["s1", "s2", "s3", "s4", "s5", "s6"], f"실행 순서: {nm([e['sid'] for e in starts])}")
        hook_t = {e["sid"]: e["t"] for e in hooks}
        for a, b in zip(starts, starts[1:]):
            check(b["t"] >= hook_t.get(a["sid"], 1 << 62), f"{nm(a['sid'])} 의 SessionStart 전에 {nm(b['sid'])} 가 뜸 (동시 실행)")
        check(all(e["dau"] == "1" for e in starts), f"세션에 DISABLE_AUTOUPDATER=1 이 없음: {[e['dau'] for e in starts]}")
        check(all(e["dau"] == "1" for e in log if e["kind"] == "version"), "--version 점검에도 자동 업데이트 끔")
        check(nm(sids_of(st)) == [[["s1"], ["s2", "s3"], ["s4"]], [["s5"], ["s6"]]], f"배치: {nm(sids_of(st))}")
        m, w2 = st["windows"]
        check(m["is_main"] and m["active"] == 1 and m["tabs"][1]["focused"] == 1, f"활성 탭·포커스: {m['active']}, {m['tabs'][1]['focused']}")
        r = m["tabs"][1]["ratios"]
        check(abs(r[0] - 0.3) < 0.01 and abs(r[1] - 0.7) < 0.01, f"비율: {r}")
        check(w2["active"] == 1, "보조 창 활성 탭")
        check(not old.exists(), "오래된 .old 찌꺼기가 안 지워짐")
        check(fresh.exists(), "막 생긴 .new 는 남겨야 함 (다른 claude 가 쓰는 중일 수 있음)")
        check(st["version"] == "2.1.333", f"버전: {st['version']}")
        # 실행 중 pane 들이 모두 진짜 프로세스
        check(all(p["pid"] for w in st["windows"] for t in w["tabs"] for p in t["panes"]), "pid 없는 pane")
        # 저장된 배치도 같음 (대화 파일 없는 S[6] 은 빠짐)
        time.sleep(1)
        check(nm(layout_sids(read_layout(h))) == [[["s1"], ["s2", "s3"], ["s4"]], [["s5"], ["s6"]]], f"저장 배치: {nm(layout_sids(read_layout(h)))}")
        check(nm([e["session_id"] for e in read_legacy(h)]) == ["s1", "s2", "s3", "s4", "s5", "s6"], "open-sessions 는 탭 순서")
    finally:
        app.quit()


@scenario
def t2_edits_persist_and_roundtrip():
    """탭 이동·분할·닫기·확대·비율·창 빼기·끝난 pane 이 저장되고, 껐다 켜면 그대로"""
    h = make_home("t2", S[:6])
    write_layout(h, [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[0]]), tab(h, [S[1], S[2]]), tab(h, [S[3]]), tab(h, [S[4]]), tab(h, [S[5]])]}])
    app = App(h, port())
    try:
        app.wait_all_started()
        ok = lambda r: check(r == "ok", f"명령 실패: {r}")
        ok(app.cmd("move-tab 0 4"))          # [s2,s3] [s4] [s5] [s6] [s1]
        ok(app.cmd("close-pane 0 0"))        # [s3] [s4] [s5] [s6] [s1]
        ok(app.cmd(f"split-resume 1 {S[0]}"))  # [s3] [s4,s1'] ...  (다른 세션으로 분할)
        ok(app.cmd("divider 1 0 0.25"))
        ok(app.cmd("split 1"))               # 같은 세션 분할: [s4, s1, s1]? 포커스(새 pane) 기준
        ok(app.cmd("zoom 1 0"))
        ok(app.cmd("detach 3"))              # [s6] 을 새 창으로
        app.wait(lambda st: len(st["windows"]) == 2, "새 창")
        ok(app.cmd("activate 2"))
        st = app.wait(lambda st: st["waiting"] == 0, "분할 pane 실행")
        main = st["windows"][0]
        before = nm(sids_of(st))
        check(before[0] == [["s3"], ["s4", "s1", "s1"], ["s5"], ["s1"]] or before[0][1][0] == "s4", f"편집 뒤 배치: {before}")
        # s5 pane 을 claude 가 스스로 끝냄 (exit) → 잠깐은 남고 15초 뒤 기록에서 빠짐
        ok(app.cmd("pane-type 2 0 exit\\r"))
        app.wait(lambda st: st["windows"][0]["tabs"][2]["panes"][0]["exited"], "s5 끝남", 15)
        time.sleep(1.5)
        check("s5" in str(nm(layout_sids(read_layout(h)))), "막 끝난 pane 은 잠깐 기록에 남아야 함 (Windows 종료 대비)")
        time.sleep(16)
        saved = read_layout(h)
        check("s5" not in str(nm(layout_sids(saved))), f"끝난 지 오래된 pane 이 기록에 남음: {nm(layout_sids(saved))}")
        expected = nm(sids_of(app.state()))
        expected = [[[x for x in t if x != "s5"] for t in w if [x for x in t if x != "s5"]] for w in expected]
        check(nm(layout_sids(saved)) == expected, f"저장 {nm(layout_sids(saved))} != 화면 {expected}")
        st = app.state()
        main_saved = saved["windows"][0]
        live_main = st["windows"][0]
        live_tab1 = live_main["tabs"][1]
        check(main_saved["tabs"][1]["zoomed"] == live_tab1["zoomed"], "확대 상태 저장")
        check(all(abs(a - b) < 1e-4 for a, b in zip(main_saved["tabs"][1]["ratios"], live_tab1["ratios"])), "비율 저장")
    finally:
        app.quit()
    saved = read_layout(h)
    # 다시 켜면 그대로 (끝난 s5 는 안 열림)
    app = App(h, port())
    try:
        st = app.wait_all_started()
        check(nm(sids_of(st)) == nm(layout_sids(saved)), f"다시 켠 배치 {nm(sids_of(st))} != 저장 {nm(layout_sids(saved))}")
        for lw, sw in zip(saved["windows"], st["windows"]):
            check(lw["active_tab"] == sw["active"], f"활성 탭 {lw['active_tab']} != {sw['active']}")
            for lt, stt in zip(lw["tabs"], sw["tabs"]):
                check(lt["focused"] == stt["focused"] and lt["zoomed"] == stt["zoomed"], "포커스·확대")
                check(all(abs(a - b) < 1e-4 for a, b in zip(lt["ratios"], stt["ratios"])), f"비율 {lt['ratios']} {stt['ratios']}")
        starts = [e for e in fake_log(h) if e["kind"] == "session-start"]
        # 두 번째 실행의 순서 = 저장 배치를 펼친 순서
        flat = [p["session_id"] for w in saved["windows"] for t in w["tabs"] for p in t["panes"]]
        second = [e["sid"] for e in starts][-len(flat):]
        check(nm(second) == nm(flat), f"두 번째 실행 순서 {nm(second)} != {nm(flat)}")
    finally:
        app.quit()


@scenario
def t3_update_breaks_exe_then_repaired():
    """업데이트가 claude.exe 를 없애 버려도(실제 사고) 원본으로 되살리고 세션은 정상"""
    h = make_home("t3", S[:3])
    write_layout(h, [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[0]]), tab(h, [S[1]]), tab(h, [S[2]])]}])
    app = App(h, port(), {"TABSY_FAKE_UPDATE_BREAK": "1"})
    try:
        st = app.wait_all_started()
        log = fake_log(h)
        check(any(e["kind"] == "update-broke" and e["ok"] for e in log), "사고 재현이 안 됨")
        check((h / ".local" / "bin" / "claude.exe").exists(), "claude.exe 가 되살아나지 않음")
        check("되살림" in (st["bin_msg"] or ""), f"점검 결과 문구: {st['bin_msg']}")
        starts = [e for e in log if e["kind"] == "session-start"]
        check(len(starts) == 3, f"세션 실행 수 {len(starts)}")
        check(all(p["pid"] and not p["exited"] for t in st["windows"][0]["tabs"] for p in t["panes"]), "세션이 안 뜸")
    finally:
        app.quit()


@scenario
def t4_exe_missing_at_start_restored_before_sessions():
    """켤 때 claude.exe 가 이미 없음 → 세션 띄우기 전에 되살림"""
    h = make_home("t4", S[:2], exe=False)
    write_layout(h, [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[0], S[1]])]}])
    app = App(h, port())
    try:
        st = app.wait_all_started()
        check((h / ".local" / "bin" / "claude.exe").exists(), "되살리지 않음")
        check(st["bin"] == "Ready", st["bin"])
        log = fake_log(h)
        starts = [e for e in log if e["kind"] == "session-start"]
        check(len(starts) == 2, f"세션 수 {len(starts)}")
        check(all(p["pid"] for p in st["windows"][0]["tabs"][0]["panes"]), "세션이 안 뜸")
    finally:
        app.quit()


@scenario
def t5_unrecoverable_does_not_hang():
    """원본도 없고 exe 도 없음 → 쓸 수 없음으로 알리고, 대기 pane 은 실패로 끝나며 줄이 멈추지 않음"""
    h = make_home("t5", S[:3], versions=False, exe=False)
    write_layout(h, [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[0]]), tab(h, [S[1]]), tab(h, [S[2]])]}])
    app = App(h, port())
    try:
        st = app.wait(lambda st: st["waiting"] == 0 and st["bin"].startswith("Broken") and all(p["exited"] for t in st["windows"][0]["tabs"] for p in t["panes"]), "쓸 수 없음 처리", 60)
        check(len(st["windows"][0]["tabs"]) == 3, "탭은 그대로 남아야 함")
    finally:
        app.quit()


@scenario
def t6_new_session_waits_while_updating():
    """업데이트 중에 연 새 세션은 기다렸다가 업데이트가 끝난 뒤 뜸 (시작 때와 수동 점검 때 모두)"""
    h = make_home("t6", [])
    app = App(h, port(), {"TABSY_FAKE_UPDATE_MS": "4000"})
    try:
        app.wait(lambda st: st["bin"] == "Updating", "업데이트 시작", 20)
        check(app.cmd(f"new {h / 'proj'}") == "ok", "new 실패")
        st = app.state()
        p = st["windows"][0]["tabs"][0]["panes"][0]
        check(p["waiting"] and p["idle"] and p["pid"] is None, f"업데이트 중인데 바로 뜸: {p}")
        st = app.wait_all_started(30)
        log = fake_log(h)
        upe = [e for e in log if e["kind"] == "update-end"]
        starts = [e for e in log if e["kind"] == "session-start"]
        check(len(starts) == 1 and starts[0]["t"] >= upe[0]["t"], "업데이트가 끝나기 전에 뜸")
        # 수동 점검(설정의 Claude Code 업데이트 단추와 같은 길)
        check(app.cmd("claude-check") == "ok", "점검 명령")
        app.wait(lambda st: st["bin"] == "Updating", "두 번째 업데이트 시작", 20)
        check(app.cmd(f"new {h / 'proj'}") == "ok", "new 실패")
        st = app.wait_all_started(30)
        log = fake_log(h)
        upe = [e for e in log if e["kind"] == "update-end"]
        starts = [e for e in log if e["kind"] == "session-start"]
        check(len(upe) == 2 and len(starts) == 2 and starts[1]["t"] >= upe[1]["t"], "두 번째 업데이트 중에 뜸")
        # 이미 떠 있던 세션은 업데이트 동안 그대로 살아 있음
        check(not st["windows"][0]["tabs"][0]["panes"][0]["exited"], "기존 세션이 죽음")
    finally:
        app.quit()


@scenario
def t7_two_instances_never_update_at_once():
    """Tabsy 두 개가 동시에 켜져도 claude update 는 겹치지 않음 (프로세스 사이 잠금)"""
    ha = make_home("t7a", [])
    hb = make_home("t7b", [])
    a = App(ha, port(), {"TABSY_FAKE_UPDATE_MS": "2500"})
    b = App(hb, port(), {"TABSY_FAKE_UPDATE_MS": "2500"})
    try:
        a.wait(lambda st: st["bin"] == "Ready", "a 준비", 30)
        b.wait(lambda st: st["bin"] == "Ready", "b 준비", 30)
        spans = []
        for h in (ha, hb):
            log = fake_log(h)
            s = [e["t"] for e in log if e["kind"] == "update-start"]
            e = [e["t"] for e in log if e["kind"] == "update-end"]
            check(len(s) == 1 and len(e) == 1, f"update 횟수 {len(s)}")
            spans.append((s[0], e[0]))
        spans.sort()
        check(spans[0][1] <= spans[1][0], f"두 update 가 겹침: {spans}")
    finally:
        a.quit()
        b.quit()


@scenario
def t8_legacy_list_only():
    """배치 파일 없이 옛 open-sessions.json 만 있으면: 그 순서대로 탭 하나씩, 그 뒤로는 배치 파일이 생김"""
    h = make_home("t8", S[:3])
    app_dir = h / ".simple-claude-manager"
    (app_dir / "open-sessions-dev.json").write_text(json.dumps([entry(h, S[2]), entry(h, S[0]), entry(h, S[1])]), encoding="utf-8")
    app = App(h, port())
    try:
        st = app.wait_all_started()
        check(nm(sids_of(st)) == [[["s3"], ["s1"], ["s2"]]], f"배치 {nm(sids_of(st))}")
        starts = [e["sid"] for e in fake_log(h) if e["kind"] == "session-start"]
        check(nm(starts) == ["s3", "s1", "s2"], f"순서 {nm(starts)}")
        check(st["windows"][0]["active"] == 2, "예전처럼 마지막 탭이 활성")
        time.sleep(1)
        check(nm(layout_sids(read_layout(h))) == [[["s3"], ["s1"], ["s2"]]], "배치 파일이 생겨야 함")
    finally:
        app.quit()


@scenario
def t9_restore_off_and_close_secondary_window():
    """복원을 끄면 아무것도 안 엶 / 보조 창만 닫으면 그 창 세션은 잊음"""
    h = make_home("t9", S[:3])
    (h / ".simple-claude-manager" / "config.json").write_text(json.dumps({"restore_sessions": False}), encoding="utf-8")
    write_layout(h, [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[0]])]}])
    app = App(h, port())
    try:
        st = app.wait(lambda st: st["bin"] == "Ready", "준비", 30)
        check(sids_of(st) == [[]], f"복원을 껐는데 열림: {sids_of(st)}")
        check(not [e for e in fake_log(h) if e["kind"] == "session-start"], "세션이 뜸")
        # 새로 열고 보조 창으로 뺀 뒤 그 창만 닫기 → 그 세션은 잊음
        app.cmd(f"resume {S[1]}")
        app.cmd(f"resume {S[2]}")
        app.wait_all_started()
        app.cmd("detach 1")
        app.wait(lambda st: len(st["windows"]) == 2, "보조 창")
        time.sleep(1)
        check(nm(layout_sids(read_layout(h))) == [[["s2"]], [["s3"]]], f"저장 {nm(layout_sids(read_layout(h)))}")
        app.cmd("w1 close-tab 0")
        app.wait(lambda st: len(st["windows"]) == 1, "보조 창 닫힘")
        time.sleep(1)
        check(nm(layout_sids(read_layout(h))) == [[["s2"]]], f"보조 창 세션이 남음: {nm(layout_sids(read_layout(h)))}")
    finally:
        app.quit()

@scenario
def t10_click_reaches_fullscreen_app():
    """클릭: 전체 화면 앱에만 누름·뗌으로 전달 / 끌기·더블클릭은 글자 선택 / 다른 pane 을 누른 첫 클릭은 포커스만 / 브로드캐스트로 안 퍼짐"""
    h = make_home("t10", [])
    js = h / "mouse.js"
    # 받은 입력을 그대로 기록. q 를 받으면 전체 화면·마우스 모드를 끔
    js.write_text("""const fs=require('fs'),f=process.argv[2]+process.pid+'.log';process.stdin.setRawMode(true);
process.stdout.write('\\x1b[?1049h\\x1b[?1000h\\x1b[?1006h\\x1b[2J\\x1b[H'+Array(12).fill('hello world sample text').join('\\r\\n'));
process.stdin.on('data',d=>{fs.appendFileSync(f,d);if(d.toString()==='q')process.stdout.write('\\x1b[?1006l\\x1b[?1000l\\x1b[?1049l')});fs.writeFileSync(f,'');""", encoding="utf-8")
    logs = []  # pane 순서대로 (나누면 같은 명령이 새 pane 에서 한 번 더 돈다)

    def new_log(_):
        logs.extend(p for p in h.glob("in-*.log") if p not in logs)
        return True
    app = App(h, port())
    try:
        app.wait(lambda st: st["bin"] == "Ready", "준비")
        app.cmd(f"shell node {js} {h}\\in-")
        app.wait(lambda st: new_log(st) and len(logs) == 1, "첫 앱")
        read = lambda i=0: logs[i].read_bytes()
        time.sleep(1)

        # 화면 오른쪽 아래쪽 = 글자 위가 아닌 터미널 안
        app.cmd("click 700 300")
        time.sleep(0.5)
        got = read()
        m = re.fullmatch(rb"\x1b\[<0;(\d+);(\d+)M\x1b\[<0;(\d+);(\d+)m", got)
        check(m and m[1] == m[3] and m[2] == m[4], f"클릭 한 번 = 누름+뗌: {got}")
        col, row = int(m[1]), int(m[2])
        app.cmd("click 700 400")
        time.sleep(0.5)
        m2 = re.search(rb"<0;(\d+);(\d+)m$", read())
        check(int(m2[1]) == col and int(m2[2]) > row, f"누른 자리를 따라감: {read()}")

        n = len(read())
        for c in ("down 400 300", "drag-move 500 300", "drag-move 600 300", "up 600 300"):
            app.cmd(c)
        time.sleep(0.5)
        check(len(read()) == n, f"끌기는 앱에 안 보냄: {read()[n:]}")
        for c in ("down 400 300 2", "up 400 300 2"):
            app.cmd(c)
        time.sleep(0.5)
        check(len(read()) == n, f"더블클릭은 앱에 안 보냄: {read()[n:]}")

        # 둘로 나누고 오른쪽에서도 같은 앱
        app.cmd("split 0")
        app.wait(lambda st: new_log(st) and len(logs) == 2, "둘째 앱")
        time.sleep(1)
        app.cmd("focus-pane 0 1")
        n0, n1 = len(read(0)), len(read(1))
        app.cmd("click 400 300")
        time.sleep(0.5)
        check(app.state()["windows"][0]["tabs"][0]["focused"] == 0, "첫 클릭으로 포커스 이동")
        check((len(read(0)), len(read(1))) == (n0, n1), f"포커스만 옮기는 클릭은 안 보냄: {read(0)[n0:]} {read(1)[n1:]}")
        app.cmd("broadcast 0")
        app.cmd("click 400 300")
        time.sleep(0.5)
        check(len(read(0)) > n0, "두 번째 클릭은 전달")
        check(len(read(1)) == n1, f"브로드캐스트로 안 퍼짐: {read(1)[n1:]}")
        app.cmd("broadcast 0")

        # 전체 화면을 끈 앱(보통 셸 화면)에는 안 보냄
        app.cmd("pane-type 0 0 q")
        time.sleep(0.7)
        n0 = len(read(0))
        app.cmd("click 400 300")
        time.sleep(0.5)
        check(len(read(0)) == n0, f"전체 화면이 아니면 안 보냄: {read(0)[n0:]}")
    finally:
        app.quit()



print()
ok = sum(1 for r in results if r[1] == "통과")
for name, res, secs, err in results:
    print(f"[{res}] {name} ({secs:.1f}초)")
    if err:
        print("    " + err.replace("\n", "\n    "))
print(f"\n{ok}/{len(results)} 통과")
sys.exit(0 if ok == len(results) else 1)
