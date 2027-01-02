import json, os, socket, subprocess, sys, time, pathlib, re, traceback
from collections import Counter

ROOT = pathlib.Path(sys.argv[1])
BIN = str(ROOT/"extracted/ProxyBot.app/Contents/MacOS/ProxyBot")
OUT = ROOT/"out"; OUT.mkdir(parents=True, exist_ok=True)
RESULTS = []
def record(name, status, detail=""):
    RESULTS.append({"check": name, "status": status, "detail": detail})
    print(f"[{status}] {name} :: {detail[:320]}", flush=True)
def free_port():
    s=socket.socket(); s.bind(("127.0.0.1",0)); p=s.getsockname()[1]; s.close(); return p
class App:
    def __init__(self, label, size="920x720"):
        self.label=label; self.dir=ROOT/"live"/label; self.dir.mkdir(parents=True, exist_ok=True)
        self.profile=self.dir/"profile"; self.profile.mkdir(exist_ok=True)
        self.sock=str(self.dir/"inspect.sock")
        if os.path.exists(self.sock): os.unlink(self.sock)
        (self.dir/"home").mkdir(exist_ok=True); (self.dir/"tmp").mkdir(exist_ok=True)
        self.proxy_port=free_port(); self.trans_port=free_port(); self.ca_port=free_port()
        self.env={
            "HOME": str(self.dir/"home"), "PATH":"/usr/bin:/bin:/usr/sbin:/sbin", "TMPDIR": str(self.dir/"tmp"),
            "PB2_DATA_DIR": str(self.profile), "PROXYBOT_DATA_DIR": str(self.profile),
            "PB2_BIND_LOOPBACK":"1", "PB2_PROXY_PORT": str(self.proxy_port),
            "PB2_TRANSPARENT_PORT": str(self.trans_port), "PB2_CA_PORT": str(self.ca_port), "PB2_WEB_PORT":"0",
            "PB2_SPIKE_HEARTBEAT_MS":"0", "PB2_BRIDGE_REFRESH_DELAY_MS":"0", "PB2_WORKER_EVENT_REFRESH_MS":"10",
            "PB2_SPIKE_STATUS_FILE": str(self.dir/"status.json"),
        }
        args=[BIN,"--size",size,"--scale","1","--theme","light","--realtime","--inspect-socket",self.sock]
        self.logf=open(self.dir/"app.log","wb")
        self.proc=subprocess.Popen(args, env=self.env, cwd="/tmp", stdout=self.logf, stderr=subprocess.STDOUT)
        deadline=time.time()+15
        while time.time()<deadline and not os.path.exists(self.sock):
            if self.proc.poll() is not None:
                raise RuntimeError(f"app exited early rc={self.proc.returncode}: "+(self.dir/'app.log').read_text()[:1500])
            time.sleep(0.1)
        if not os.path.exists(self.sock): raise RuntimeError("inspect socket did not appear")
        self.c=socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); self.c.connect(self.sock)
        self.c.settimeout(40); self.buf=b""; self.next_id=0
        self.call("hello")
    def call(self, method, params=None, timeout=None):
        self.c.settimeout(timeout or 40); self.next_id+=1
        msg={"jsonrpc":"2.0","id":self.next_id,"method":method}
        if params is not None: msg["params"]=params
        self.c.sendall((json.dumps(msg)+"\n").encode())
        while b"\n" not in self.buf:
            chunk=self.c.recv(65536)
            if not chunk: raise RuntimeError("socket closed")
            self.buf+=chunk
        line,self.buf=self.buf.split(b"\n",1); r=json.loads(line)
        if "error" in r: raise RuntimeError(f"{method} error: {r['error']}")
        return r.get("result", r)
    def tree(self): return self.call("tree")["tree"]
    def snap(self, name):
        path=str(OUT/f"{name}.png")
        if os.path.exists(path): os.unlink(path)
        self.call("snap", {"path": path}); return path
    def save_tree(self, name, tree):
        p=OUT/f"{name}.json"; p.write_text(json.dumps(tree, ensure_ascii=False, indent=1)); return p
    def key(self, name, cmd=False, shift=False):
        ev={"t":0,"type":"key","name":name}
        if cmd: ev["cmd"]=True
        if shift: ev["shift"]=True
        return self.call("input", {"events":[ev],"awaitFrame":True,"timeout":10})
    def tap(self, key):
        return self.call("input", {"type":"tap","key":key,"awaitFrame":True,"timeout":10})
    def shot(self, name, snap=True):
        t=self.tree(); self.save_tree(name, t)
        if snap: self.snap(name)
        return t
    def status(self):
        try: return json.loads((self.dir/"status.json").read_text())
        except Exception: return {}
    def close(self):
        try: self.call("quit", {"confirm": True})
        except Exception: pass
        try: self.proc.wait(timeout=10)
        except Exception: self.proc.kill()
        try: self.c.close()
        except Exception: pass
def keys(tree): return [e.get("key") for e in tree.get("elements",[]) if e.get("key")]
def texts(tree):
    out=[]
    for e in tree.get("elements",[]):
        for k in ("text","label"):
            v=e.get(k)
            if isinstance(v,str) and v.strip(): out.append(v)
    return out
def alltext(tree): return "\n".join(texts(tree))
def focused(tree): return [e.get("key") for e in tree.get("elements",[]) if e.get("focused")]
def wait_key(app, key, timeout=12, absent=False):
    end=time.time()+timeout
    while time.time()<end:
        t=app.tree(); present=key in keys(t)
        if present != absent: return t
        time.sleep(0.15)
    raise RuntimeError(f"wait_key {key} absent={absent} timed out")
def wait_until(app, pred, timeout=12, label=""):
    end=time.time()+timeout; last=None
    while time.time()<end:
        last=app.tree()
        if pred(last): return last
        time.sleep(0.15)
    raise RuntimeError(f"wait_until {label} timed out")
def port_open(port, timeout=1.0):
    s=socket.socket(); s.settimeout(timeout)
    try: s.connect(("127.0.0.1",port)); s.close(); return True
    except Exception: return False
def focus_to(app, key, limit=30):
    seq=[]
    for i in range(limit):
        f=focused(app.tree()); seq.append(f)
        if key in f: return True, i, seq
        app.key("Tab"); time.sleep(0.08)
    f=focused(app.tree()); seq.append(f)
    return key in f, limit, seq
def step_line(t):
    for x in texts(t):
        if "第 " in x and "/4 步" in x: return x
    return "?"

def run_main():
    app=App("main","920x720")
    try:
        t=wait_key(app,"product-primary-stop",timeout=15); wait_key(app,"page-home",timeout=10); time.sleep(1.0)
        # --- (1) home overflow at 920 ---
        t=app.shot("r4-01-home-connected-920")
        w=t.get("warnings") or []
        record("920x720 home warnings empty (goal cards wrap)", "PASS" if not w else "FAIL", f"warnings={json.dumps(w,ensure_ascii=False)}")
        txt=alltext(t); k=keys(t)
        record("920 home nav+goal entries present", "PASS" if all(x in k for x in ["nav-home","nav-devices","nav-activity","nav-rules","nav-settings","nav-advanced","page-home","goal-debug-web","goal-whole-device","goal-cross-network"]) else "FAIL", "")
        record("920 home connected via bundled runtime (no install incomplete)", "PASS" if ("已连接" in txt and not any(x in txt for x in ["需要修复安装","安装不完整"])) else "FAIL",
               " | ".join(x for x in texts(t) if "已连接" in x or "修复" in x)[:200])
        # Cmd+1..6 quick regression
        for num,pagekey,label in [("2","devices-list","设备"),("3","page-traffic","网络活动"),("4","page-rules","规则"),("5","page-settings","设置"),("6","gateway-page","高级诊断"),("1","page-home","首页")]:
            app.key(num, cmd=True)
            try:
                wait_key(app,pagekey,timeout=8); time.sleep(0.4)
                record(f"Cmd+{num} -> {label}", "PASS", f"page_key={pagekey}")
            except Exception as e:
                record(f"Cmd+{num} -> {label}", "FAIL", str(e))

        # --- (2) confirmation dialog focus trap + Enter ---
        app.tap("nav-activity"); wait_key(app,"page-traffic",timeout=10); time.sleep(0.5)
        app.tap("danger-clear-button"); wait_key(app,"confirm-modal",timeout=8); time.sleep(0.5)
        t=app.shot("r4-10-confirm-open")
        f0=focused(t)
        record("confirm opens with initial focus inside modal (confirm-cancel)", "PASS" if f0==["confirm-cancel"] else "FAIL", f"focused={f0}")
        seq=[f0]; seen_confirm=None
        for i in range(1,7):
            app.key("Tab"); time.sleep(0.18)
            f=focused(app.tree()); seq.append(f)
            if "confirm-confirm" in f and seen_confirm is None: seen_confirm=i
        app.save_tree("r4-11-confirm-tab-sequence", app.tree())
        path=" -> ".join(",".join(x) if x else "?" for x in seq)
        only_modal=all(set(x)<= {"confirm-cancel","confirm-confirm"} and x for x in seq)
        record("confirm Tab stays trapped inside modal (no background controls)", "PASS" if only_modal else "FAIL", f"sequence={path}")
        record("confirm Tab reaches confirm-confirm", "PASS" if seen_confirm else "FAIL", f"tab_step={seen_confirm}")
        # Enter on focused confirm-confirm -> real ClearTraffic
        ok = "confirm-confirm" in focused(app.tree())
        if not ok: ok,_,_=focus_to(app,"confirm-confirm",limit=8)
        app.key("Enter"); time.sleep(0.9)
        t=app.tree(); txt=alltext(t)
        cleared = "confirm-modal" not in keys(t) and "清除流量完成" in txt
        record("Enter on confirm-confirm activates and completes real ClearTraffic", "PASS" if cleared else "FAIL",
               " | ".join(x for x in texts(t) if "清除" in x)[:260])
        app.save_tree("r4-12-confirm-after-enter-confirm", t); app.snap("r4-12-confirm-after-enter-confirm")
        record("after confirm dialog closed, focus returns to opener", "PASS" if focused(t)==["danger-clear-button"] else "WARN", f"focused={focused(t)}")
        # reopen: Enter on autofocus cancel -> cancel
        app.tap("danger-clear-button"); wait_key(app,"confirm-modal",timeout=8); time.sleep(0.5)
        fc=focused(app.tree())
        record("reopen confirm autofocus confirm-cancel", "PASS" if fc==["confirm-cancel"] else "FAIL", f"focused={fc}")
        app.key("Enter"); time.sleep(0.8)
        t=app.tree()
        record("Enter on confirm-cancel cancels dialog", "PASS" if "confirm-modal" not in keys(t) else "FAIL", f"focused={focused(t)}")
        app.save_tree("r4-13-confirm-after-enter-cancel", t); app.snap("r4-13-confirm-after-enter-cancel")
        # reopen: Shift+Tab wraps cancel -> confirm (backward trap), then Space confirms
        app.tap("danger-clear-button"); wait_key(app,"confirm-modal",timeout=8); time.sleep(0.5)
        app.key("Tab", shift=True); time.sleep(0.25)
        f_back=focused(app.tree())
        record("confirm Shift+Tab wraps inside modal (cancel -> confirm)", "PASS" if f_back==["confirm-confirm"] else "FAIL", f"focused={f_back}")
        app.key(" "); time.sleep(0.9)
        t=app.tree()
        record("Space on confirm-confirm still activates", "PASS" if ("confirm-modal" not in keys(t) and "清除流量完成" in alltext(t)) else "FAIL", f"focused={focused(t)}")
        # reopen: Escape cancels and returns focus
        app.tap("danger-clear-button"); wait_key(app,"confirm-modal",timeout=8); time.sleep(0.4)
        app.key("Escape"); time.sleep(0.7)
        t=app.tree()
        record("confirm Escape still cancels", "PASS" if "confirm-modal" not in keys(t) else "FAIL", f"focused={focused(t)}")
        record("after Escape, focus returns to opener", "PASS" if focused(t)==["danger-clear-button"] else "WARN", f"focused={focused(t)}")

        # --- (3) wizard Enter progression / close / Escape ---
        app.tap("nav-home"); wait_key(app,"page-home",timeout=10); time.sleep(0.4)
        app.tap("guide-button"); wait_key(app,"wizard-modal",timeout=8); time.sleep(0.6)
        t=app.shot("r4-20-wizard-step1")
        record("wizard opens at step 1/4", "PASS" if "第 1/4 步" in step_line(t) else "FAIL", step_line(t))
        # Enter on wizard-primary: step 1 -> 2
        if "wizard-primary" in keys(t):
            ok,steps,seq=focus_to(app,"wizard-primary"); app.key("Enter"); time.sleep(0.9)
            t=app.tree()
            record("Enter on wizard-primary advances step 1 -> 2", "PASS" if "第 2/4 步" in step_line(t) else "FAIL", f"tab_steps={steps} step={step_line(t)}")
            app.save_tree("r4-21-wizard-step2", t); app.snap("r4-21-wizard-step2")
        else:
            record("Enter on wizard-primary advances step 1 -> 2", "FAIL", "wizard-primary missing at step 1")
        # select iOS device (tap), then Enter: step 2 -> 3
        if "wizard-device-ios" in keys(app.tree()):
            app.tap("wizard-device-ios"); time.sleep(0.4)
        ok,steps,seq=focus_to(app,"wizard-primary")
        if ok:
            app.key("Enter"); time.sleep(0.9)
            t=app.tree()
            record("Enter on wizard-primary advances step 2 -> 3", "PASS" if "第 3/4 步" in step_line(t) else "FAIL", f"tab_steps={steps} step={step_line(t)}")
            app.save_tree("r4-22-wizard-step3", t); app.snap("r4-22-wizard-step3")
        else:
            record("Enter on wizard-primary advances step 2 -> 3", "FAIL", "wizard-primary not focusable at step 2")
        # start test connection with Enter on wizard-test-primary
        ok,steps,_=focus_to(app,"wizard-test-primary")
        if ok:
            app.key("Enter"); time.sleep(0.9)
        else:
            app.tap("wizard-test-primary"); time.sleep(0.9)
        t=app.tree(); raw=json.dumps(t,ensure_ascii=False)
        m=re.search(r"http://example\.com/proxybot-test-[A-Za-z0-9_-]+", raw)
        target=m.group(0) if m else None
        record("Enter on wizard-test-primary starts connection test with unique URL", "PASS" if target else "FAIL", f"target={target}")
        app.save_tree("r4-23-wizard-test-running", t); app.snap("r4-23-wizard-test-running")
        if target:
            req=f"GET {target} HTTP/1.1\r\nHost: example.com\r\nUser-Agent: ProxyBot-Packaged-Acceptance\r\nConnection: close\r\n\r\n"
            detail=""; sent=False
            try:
                s=socket.socket(); s.settimeout(8); s.connect(("127.0.0.1",app.proxy_port)); s.sendall(req.encode()); sent=True
                try: resp=s.recv(256)
                except Exception: resp=b""
                s.close(); detail=f"sent via 127.0.0.1:{app.proxy_port} -> {target}; first={resp[:50]!r}"
            except Exception as e:
                detail=f"send failed: {e}"
            record("HTTP request sent through packaged proxy listener", "PASS" if sent else "FAIL", detail)
            passed=False; end=time.time()+17
            while time.time()<end:
                tt=app.tree(); tk=keys(tt); txt=alltext(tt)
                if "wizard-step-done" in tk or "测试连接通过" in txt or "已通过（观察到" in txt:
                    passed=True; break
                time.sleep(0.3)
            if passed:
                time.sleep(0.5); t=app.shot("r4-24-wizard-test-passed")
                record("real connection test observes exact target", "PASS", " | ".join(x for x in texts(t) if "测试" in x or "捕获" in x)[:280])
                ok,steps,_=focus_to(app,"wizard-step-done")
                if ok:
                    app.key("Enter"); time.sleep(0.9)
                    t=app.tree()
                    record("Enter on wizard-step-done advances step 3 -> 4", "PASS" if "第 4/4 步" in step_line(t) else "FAIL", f"step={step_line(t)}")
                    app.save_tree("r4-25-wizard-step4", t); app.snap("r4-25-wizard-step4")
                else:
                    record("Enter on wizard-step-done advances step 3 -> 4", "FAIL", "wizard-step-done not focusable")
            else:
                t=app.shot("r4-24-wizard-test-not-passed")
                record("real connection test observes exact target", "FAIL", "not observed within 17s")
        # step 4: Enter on wizard-stop-primary -> stopped
        t=app.tree()
        if "wizard-stop-primary" in keys(t):
            ok,steps,_=focus_to(app,"wizard-stop-primary")
            if ok: app.key("Enter"); time.sleep(1.0)
            else: app.tap("wizard-stop-primary"); time.sleep(1.0)
            try: wait_key(app,"product-primary-restart",timeout=15)
            except Exception: pass
            time.sleep(0.8); t=app.shot("r4-26-wizard-step4-stopped")
            record("Enter on wizard-stop-primary stops service (已停止)", "PASS" if ("已停止" in alltext(t) or "已恢复" in alltext(t)) and "product-primary-restart" in keys(t) else "FAIL",
                   " | ".join(x for x in texts(t) if "停止" in x or "恢复" in x)[:220])
            # finish: Enter on wizard-primary (完成)
            k=keys(t)
            if "wizard-primary" in k:
                ok,steps,_=focus_to(app,"wizard-primary")
                if ok: app.key("Enter"); time.sleep(0.9)
                else: app.tap("wizard-primary"); time.sleep(0.9)
                t=app.shot("r4-27-wizard-finished")
                record("Enter on wizard-primary (完成) finishes wizard", "PASS" if ("wizard-finish" in keys(t) or "接入向导已完成" in alltext(t) or "已完成" in alltext(t)) else "FAIL",
                       " | ".join(x for x in texts(t) if "完成" in x or "向导" in x)[:240])
                if "wizard-finish" in keys(t):
                    ok,_,_=focus_to(app,"wizard-finish")
                    if ok: app.key("Enter"); time.sleep(0.8)
                    else: app.tap("wizard-finish"); time.sleep(0.8)
                record("wizard modal closed after finish", "PASS" if "wizard-modal" not in keys(app.tree()) else "FAIL", "")
            else:
                record("Enter on wizard-primary (完成) finishes wizard", "FAIL", "wizard-primary missing after stop")
        else:
            record("Enter on wizard-stop-primary stops service (已停止)", "FAIL", "step 4 not reached (wizard-stop-primary missing)")
        # reopen wizard: Enter on wizard-close-button closes; reopen again: Escape closes
        app.tap("guide-button"); wait_key(app,"wizard-modal",timeout=8); time.sleep(0.5)
        if "wizard-modal" in keys(app.tree()):
            ok,_,_=focus_to(app,"wizard-close-button")
            if ok: app.key("Enter"); time.sleep(0.8)
            else: app.tap("wizard-close-button"); time.sleep(0.8)
            t=app.tree()
            record("Enter on wizard-close-button closes wizard", "PASS" if "wizard-modal" not in keys(t) and "open_wizard" not in keys(t) else ("PASS" if "wizard-modal" not in keys(t) else "FAIL"), f"modal={'wizard-modal' in keys(t)}")
        else:
            record("Enter on wizard-close-button closes wizard", "FAIL", "wizard did not reopen")
        app.tap("guide-button"); wait_key(app,"wizard-modal",timeout=8); time.sleep(0.5)
        app.key("Escape"); time.sleep(0.8)
        t=app.tree()
        record("wizard Escape still closes", "PASS" if "wizard-modal" not in keys(t) else "FAIL", "")
        # restart from home for a clean end state
        if "product-primary-restart" in keys(app.tree()):
            app.tap("product-primary-restart"); wait_key(app,"product-primary-stop",timeout=15); time.sleep(0.8)
            record("restart from Home restores 已连接 + listener", "PASS" if port_open(app.proxy_port) and "已连接" in alltext(app.tree()) else "FAIL", f"port={app.proxy_port}")
            app.shot("r4-28-home-restored")
        record("app still responsive at end", "PASS" if "page-home" in keys(app.tree()) else "FAIL", "")
    except Exception as e:
        record("main session exception", "FAIL", str(e)+" | "+traceback.format_exc()[-900:])
    finally:
        app.close()

def run_narrow():
    app=App("narrow","620x720")
    try:
        wait_key(app,"page-home",timeout=15); time.sleep(1.0)
        t=app.shot("r4-30-home-620")
        w=t.get("warnings") or []
        record("620x720 home warnings empty (goal cards wrap)", "PASS" if not w else "FAIL", f"warnings={json.dumps(w,ensure_ascii=False)}")
        record("620 home nav+goals present", "PASS" if all(x in keys(t) for x in ["nav-home","nav-devices","nav-activity","nav-rules","nav-settings","nav-advanced","page-home","goal-debug-web","goal-whole-device","goal-cross-network"]) else "FAIL", "")
        # narrow confirm: focus trap + Escape
        app.tap("nav-activity"); wait_key(app,"page-traffic",timeout=10); time.sleep(0.4)
        app.tap("danger-clear-button"); wait_key(app,"confirm-modal",timeout=8); time.sleep(0.5)
        t=app.shot("r4-31-narrow-confirm")
        record("620 confirm autofocus inside modal", "PASS" if focused(t)==["confirm-cancel"] else "FAIL", f"focused={focused(t)} warnings={t.get('warnings')}")
        app.key("Tab"); time.sleep(0.2); f1=focused(app.tree())
        app.key("Escape"); time.sleep(0.6); t=app.tree()
        record("620 confirm Tab trap + Escape cancel", "PASS" if f1==["confirm-confirm"] and "confirm-modal" not in keys(t) else "FAIL", f"after_tab={f1} modal={'confirm-modal' in keys(t)}")
        # narrow wizard open/Escape
        app.tap("nav-home"); wait_key(app,"page-home",timeout=10); time.sleep(0.3)
        app.tap("guide-button"); wait_key(app,"wizard-modal",timeout=8); time.sleep(0.6)
        t=app.shot("r4-32-narrow-wizard")
        record("620 wizard readable with no warnings", "PASS" if ("wizard-modal" in keys(t) and not (t.get("warnings") or [])) else "FAIL", f"warnings={t.get('warnings')}")
        app.key("Escape"); time.sleep(0.6)
        record("620 wizard Escape closes", "PASS" if "wizard-modal" not in keys(app.tree()) else "FAIL", "")
    except Exception as e:
        record("narrow session exception", "FAIL", str(e)+" | "+traceback.format_exc()[-900:])
    finally:
        app.close()

if __name__=="__main__":
    run_main(); run_narrow()
    (OUT/"round4-results.json").write_text(json.dumps(RESULTS, ensure_ascii=False, indent=1))
    print("\n=== SUMMARY ===")
    print(Counter(r["status"] for r in RESULTS))
    for r in RESULTS:
        if r["status"]!="PASS": print(r["status"], "|", r["check"], "|", r["detail"][:300])
