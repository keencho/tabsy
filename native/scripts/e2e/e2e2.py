"""2차: 까다로운 상황 (e2e.py 의 준비·앱 도구를 그대로 씀)"""
import sys, time, json, uuid, shutil, subprocess
from pathlib import Path

_base, _only = sys.argv[1], sys.argv[2:]
sys.argv = [sys.argv[0], _base, "__none__"]
_src = open(str(Path(__file__).with_name("e2e.py")), encoding="utf-8").read()
exec(_src.split("@scenario\ndef t1_")[0])
ONLY = _only or None
results.clear()
PORT[0] = 47400

S = [str(uuid.UUID(int=i + 1)) for i in range(40)]
NAMES = {s: f"s{i + 1}" for i, s in enumerate(S)}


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


def starts(h):
    return [e["sid"] for e in fake_log(h) if e["kind"] == "session-start"]


def shape(l):
    """비교용: 창마다 (메인?, 활성 탭, 탭마다 (세션들, 포커스, 확대, 브로드캐스트, 비율 반올림))"""
    out = []
    for w in l["windows"]:
        tabs = []
        for t in w["tabs"]:
            panes = [p.get("session_id") or p.get("sid") for p in t["panes"]]
            tabs.append((nm(panes), t["focused"], t["zoomed"], t["broadcast"], [round(r, 3) for r in t["ratios"]]))
        out.append((w["is_main"], w.get("active_tab", w.get("active")), tabs))
    return out


@scenario
def u1_big_layout_three_cycles():
    """창 3개·탭 12개(3분할 포함)를 껐다 켜기 3번: 매번 같은 배치, 같은 순서"""
    h = make_home("u1", S[:20])
    W = [
        {"is_main": True, "bounds": None, "maximized": True, "active_tab": 3, "tabs": [
            tab(h, [S[0]]), tab(h, [S[1], S[2], S[3]], [0.2, 0.5, 0.3], focused=2), tab(h, [S[4]], broadcast=False),
            tab(h, [S[5], S[6]], [0.6, 0.4], focused=1, zoomed=1), tab(h, [S[7]]),
        ]},
        {"is_main": False, "bounds": [50, 50, 900, 700], "maximized": False, "active_tab": 2, "tabs": [
            tab(h, [S[8]]), tab(h, [S[9], S[10]], [0.5, 0.5], broadcast=True), tab(h, [S[11]]), tab(h, [S[12]]),
        ]},
        {"is_main": False, "bounds": [80, 80, 900, 700], "maximized": False, "active_tab": 0, "tabs": [
            tab(h, [S[13], S[14]], [0.35, 0.65]), tab(h, [S[15]]), tab(h, [S[16]]),
        ]},
    ]
    write_layout(h, W)
    want = shape({"windows": W})
    want_order = [p["session_id"] for w in W for t in w["tabs"] for p in t["panes"]]
    for cycle in range(3):
        app = App(h, port(), {"TABSY_FAKE_HOOK_MS": "300", "TABSY_FAKE_UPDATE_MS": "300"})
        try:
            n0 = len(starts(h))
            st = app.wait_all_started(90)
            got = shape({"windows": [{**w, "active_tab": w["active"]} for w in st["windows"]]})
            check(got == want, f"{cycle + 1}회차 배치 다름\n화면 {got}\n원래 {want}")
            check(nm(starts(h)[n0:]) == nm(want_order), f"{cycle + 1}회차 순서 {nm(starts(h)[n0:])}")
            # 브로드캐스트 탭 pane 들은 입력을 묶음 (상태만 확인)
            check(st["windows"][1]["tabs"][1]["broadcast"], "브로드캐스트 유지")
        finally:
            app.quit()
        saved = read_layout(h)
        check(shape(saved) == want, f"{cycle + 1}회차 저장 배치 다름\n{shape(saved)}")


@scenario
def u2_crash_mid_restore_loses_nothing():
    """차례로 여는 도중 앱이 강제 종료돼도, 다시 켜면 아직 안 열린 것까지 전부 복원"""
    h = make_home("u2", S[:8])
    W = [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 5, "tabs": [tab(h, [S[i]]) for i in range(8)]}]
    write_layout(h, W)
    app = App(h, port(), {"TABSY_FAKE_HOOK_MS": "1500"})
    app.wait(lambda st: sum(1 for t in st["windows"][0]["tabs"] for p in t["panes"] if p["pid"]) >= 2, "두 개쯤 열림", 40)
    st = app.state()
    check(st["waiting"] > 0, "아직 대기 중인 게 있어야 함")
    app.kill()  # 강제 종료
    check(shape(read_layout(h)) == shape({"windows": W}), f"강제 종료 뒤 기록이 줄어듦: {shape(read_layout(h))}")
    app = App(h, port(), {"TABSY_FAKE_HOOK_MS": "200"})
    try:
        st = app.wait_all_started()
        check(nm(sids_of(st)) == [[[f"s{i + 1}"] for i in range(8)]], f"{nm(sids_of(st))}")
        check(st["windows"][0]["active"] == 5, "활성 탭")
    finally:
        app.quit()


@scenario
def u3_quit_during_update_keeps_update_running():
    """업데이트 중에 Tabsy 를 꺼도 claude update 는 끝까지 돌고(죽이지 않음), 대기 pane 은 다음에 복원"""
    h = make_home("u3", S[:3])
    W = [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[0]]), tab(h, [S[1], S[2]])]}]
    write_layout(h, W)
    app = App(h, port(), {"TABSY_FAKE_UPDATE_MS": "5000"})
    app.wait(lambda st: st["bin"] == "Updating", "업데이트 시작", 20)
    check(app.state()["waiting"] == 3, "업데이트 중엔 모두 대기")
    app.quit()
    check(not [e for e in fake_log(h) if e["kind"] == "update-end"], "아직 안 끝났어야 함")
    deadline = time.time() + 15
    while time.time() < deadline and not [e for e in fake_log(h) if e["kind"] == "update-end"]:
        time.sleep(0.3)
    check([e for e in fake_log(h) if e["kind"] == "update-end"], "Tabsy 가 끝날 때 claude update 가 같이 죽음")
    check(not starts(h), "업데이트 중에 세션이 뜸")
    check(shape(read_layout(h)) == shape({"windows": W}), "대기 pane 이 기록에서 빠짐")
    app = App(h, port())
    try:
        st = app.wait_all_started()
        check(nm(sids_of(st)) == [[["s1"], ["s2", "s3"]]], f"{nm(sids_of(st))}")
    finally:
        app.quit()


@scenario
def u4_no_session_start_signal_still_progresses_in_order():
    """SessionStart 가 안 와도(hook 실패) 5초씩 기다렸다가 순서대로 계속"""
    h = make_home("u4", S[:3])
    write_layout(h, [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[i]]) for i in range(3)]}])
    app = App(h, port(), {"TABSY_FAKE_HOOK_MS": "600000"})
    try:
        st = app.wait_all_started(40)
        log = [e for e in fake_log(h) if e["kind"] == "session-start"]
        check(nm([e["sid"] for e in log]) == ["s1", "s2", "s3"], "순서")
        gaps = [(b["t"] - a["t"]) / 1000 for a, b in zip(log, log[1:])]
        check(all(4.5 <= g <= 7.5 for g in gaps), f"간격(초) {gaps}")
    finally:
        app.quit()


@scenario
def u5_close_or_move_waiting_tabs():
    """아직 안 열린 탭을 닫으면 건너뛰고, 다른 창으로 옮기면 거기서 차례에 맞게 열림"""
    h = make_home("u5", S[:5])
    write_layout(h, [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[i]]) for i in range(5)]}])
    app = App(h, port(), {"TABSY_FAKE_UPDATE_MS": "3000"})
    try:
        app.wait(lambda st: st["bin"] == "Updating", "업데이트 중", 20)
        check(app.cmd("close-tab 2") == "ok", "닫기")   # s3 닫음
        check(app.cmd("detach 2") == "ok", "새 창")     # s4 를 새 창으로
        app.wait(lambda st: len(st["windows"]) == 2, "새 창 생김")
        st = app.wait_all_started(40)
        check(nm(sids_of(st)) == [[["s1"], ["s2"], ["s5"]], [["s4"]]], f"{nm(sids_of(st))}")
        check(nm(starts(h)) == ["s1", "s2", "s4", "s5"], f"순서 {nm(starts(h))}")
        check(st["windows"][1]["tabs"][0]["panes"][0]["pid"], "옮긴 탭이 안 열림")
        time.sleep(1)
        check(nm(layout_sids(read_layout(h))) == [[["s1"], ["s2"], ["s5"]], [["s4"]]], "저장")
    finally:
        app.quit()


@scenario
def u6_shutdown_like_exit_then_kill_restores_all():
    """Windows 종료처럼 claude 들이 먼저 끝나고 곧바로 Tabsy 가 죽어도 다음에 전부 복원"""
    h = make_home("u6", S[:4])
    W = [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 1, "tabs": [tab(h, [S[0]]), tab(h, [S[1], S[2]]), tab(h, [S[3]])]}]
    write_layout(h, W)
    app = App(h, port(), {"TABSY_FAKE_HOOK_MS": "100"})
    app.wait_all_started()
    for ti, pi in [(0, 0), (1, 0), (1, 1), (2, 0)]:
        app.cmd(f"pane-type {ti} {pi} exit\\r")
    app.wait(lambda st: all(p["exited"] for t in st["windows"][0]["tabs"] for p in t["panes"]), "모두 끝남", 15)
    time.sleep(1.5)
    app.kill()
    check(shape(read_layout(h)) == shape({"windows": W}), f"막 끝난 세션이 기록에서 빠짐: {shape(read_layout(h))}")
    app = App(h, port())
    try:
        st = app.wait_all_started()
        check(nm(sids_of(st)) == [[["s1"], ["s2", "s3"], ["s4"]]], f"{nm(sids_of(st))}")
    finally:
        app.quit()


@scenario
def u7_corrupt_layout_falls_back():
    """배치 파일이 깨져 있으면 옛 목록으로 열고, 앱은 정상"""
    h = make_home("u7", S[:2])
    write_layout(h, [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[0], S[1]])]}])
    (h / ".simple-claude-manager" / "open-layout-dev.json").write_text("{ 깨짐", encoding="utf-8")
    app = App(h, port())
    try:
        st = app.wait_all_started()
        check(nm(sids_of(st)) == [[["s1"], ["s2"]]], f"{nm(sids_of(st))}")
        time.sleep(1)
        check(read_layout(h)["version"] == 1, "새 배치 파일")
    finally:
        app.quit()


@scenario
def u8_user_opens_many_quickly_while_restoring():
    """복원 중에 사용자가 새 세션을 여러 개 빠르게 열어도 다 뜨고 대기 줄이 꼬이지 않음"""
    h = make_home("u8", S[:6])
    write_layout(h, [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[i]]) for i in range(3)]}])
    app = App(h, port(), {"TABSY_FAKE_HOOK_MS": "1200"})
    try:
        app.wait(lambda st: st["bin"] == "Ready", "준비", 20)
        for i in range(3, 6):
            check(app.cmd(f"resume {S[i]}") == "ok", "resume")
        st = app.wait_all_started(40)
        got = sorted(x[0] for x in nm(sids_of(st))[0])
        check(got == ["s1", "s2", "s3", "s4", "s5", "s6"], f"{got}")
        rs = [s for s in nm(starts(h)) if s in ("s1", "s2", "s3")]
        check(rs == ["s1", "s2", "s3"], f"복원분 순서 {rs}")
        check(len(starts(h)) == 6, f"중복 실행 {nm(starts(h))}")
    finally:
        app.quit()


@scenario
def u9_osc_titles_off_restores_titles():
    """프로그램 제목 설정을 끄면 이미 바뀐 탭 제목이 바로 원래대로 (모든 탭·분할 pane)"""
    h = make_home("u9", S[:3])
    write_layout(h, [{"is_main": True, "bounds": None, "maximized": False, "active_tab": 0, "tabs": [tab(h, [S[0]]), tab(h, [S[1], S[2]])]}])
    app = App(h, port())
    titles = lambda st: [p["title"] for t in st["windows"][0]["tabs"] for p in t["panes"]]
    spots = [(0, 0), (1, 0), (1, 1)]
    want = [f"◐ work{i}" for i in range(3)]
    try:
        app.wait_all_started()
        time.sleep(2)
        base = titles(app.state())
        check(not any("◐" in t for t in base), f"처음 제목 {base}")
        for _ in range(2):
            check(app.cmd("osc-titles on") == "ok", "켜기")
            for i, (ti, pi) in enumerate(spots):
                app.cmd(f"pane-type {ti} {pi} title {want[i]}\\r")
            app.wait(lambda st: titles(st) == want, "프로그램 제목으로 바뀜", 15)
            check(app.cmd("osc-titles off") == "ok", "끄기")
            app.wait(lambda st: titles(st) == base, "원래 제목으로 돌아옴", 5)
        # 꺼져 있으면 새로 온 제목도 안 받음
        app.cmd("pane-type 0 0 title ◐ late\\r")
        time.sleep(2)
        check(titles(app.state()) == base, f"꺼진 뒤 제목 {titles(app.state())}")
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
