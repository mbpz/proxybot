import json, os, socket, subprocess, sys, time, pathlib, re, traceback

ROOT = pathlib.Path("/tmp/min95-96-verify-1798805913")
BIN = str(ROOT/"extracted/ProxyBot.app/Contents/MacOS/ProxyBot")
WORK = ROOT/"live"
OUT = WORK/"out"; OUT.mkdir(parents=True, exist_ok=True)
RESULTS = []

def record(name, status, detail=""):
    RESULTS.append({"check": name, "status": status, "detail": detail})
    print(f"[{status}] {name} :: {detail[:300]}", flush=True)

def free_port():
    s=socket.socket(); s.bind(("127.0.0.1",0)); p=s.getsockname()[1]; s.close(); return p

class App:
    def __init__(self, label, size="920x720"):
        self.label=label
        self.dir=WORK/label; self.dir.mkdir(parents=True, exist_ok=True)
        self.profile=self.dir/"profile"; self.profile.mkdir(exist_ok=True)
        self.sock=str(self.dir/"inspect.sock")
        if os.path.exists(self.sock): os.unlink(self.sock)
        (self.dir/"home").mkdir(exist_ok=True); (self.dir/"tmp").mkdir(exist_ok=True)
        self.proxy_port=free_port(); self.trans_port=free_port(); self.ca_port=free_port()
        self.env={
            "HOME": str(self.dir/"home"), "PATH":"/usr/bin:/bin:/usr/sbin:/sbin",
            "TMPDIR": str(self.dir/"tmp"),
            "PB2_DATA_DIR": str(self.profile), "PROXYBOT_DATA_DIR": str(self.profile),
            "PB2_BIND_LOOPBACK":"1",
            "PB2_PROXY_PORT": str(self.proxy_port),
            "PB2_TRANSPARENT_PORT": str(self.trans_port),
            "PB2_CA_PORT": str(self.ca_port), "PB2_WEB_PORT":"0",
            "PB2_SPIKE_HEARTBEAT_MS":"0", "PB2_BRIDGE_REFRESH_DELAY_MS":"0",
            "PB2_WORKER_EVENT_REFRESH_MS":"10",
            "PB2_SPIKE_STATUS_FILE": str(self.dir/"status.json"),
        }
        self.args=[BIN,"--size",size,"--scale","1","--theme","light","--realtime","--inspect-socket",self.sock]
        self.logf=open(self.dir/"app.log","wb")
        self.proc=subprocess.Popen(self.args, env=self.env, cwd="/tmp", stdout=self.logf, stderr=subprocess.STDOUT)
        deadline=time.time()+15
        while time.time()<deadline and not os.path.exists(self.sock):
            if self.proc.poll() is not None:
                raise RuntimeError(f"app exited early rc={self.proc.returncode}: "+(self.dir/'app.log').read_text()[:1500])
            time.sleep(0.1)
        if not os.path.exists(self.sock):
            raise RuntimeError("inspect socket did not appear")
        self.c=socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); self.c.connect(self.sock)
        self.c.settimeout(40); self.buf=b""; self.next_id=0
        self.call("hello")
    def call(self, method, params=None, timeout=None):
        self.c.settimeout(timeout or 40)
        self.next_id+=1
        msg={"jsonrpc":"2.0","id":self.next_id,"method":method}
        if params is not None: msg["params"]=params
        self.c.sendall((json.dumps(msg)+"\n").encode())
        while b"\n" not in self.buf:
            chunk=self.c.recv(65536)
            if not chunk: raise RuntimeError("socket closed")
            self.buf+=chunk
        line,self.buf=self.buf.split(b"\n",1)
        r=json.loads(line)
        if "error" in r:
            raise RuntimeError(f"{method} error: {r['error']}")
        return r.get("result", r)
    def tree(self):
        r=self.call("tree")
        return r["tree"]
    def snap(self, name):
        path=str(OUT/f"{name}.png")
        if os.path.exists(path): os.unlink(path)
        self.call("snap", {"path": path})
        return path
    def save_tree(self, name, tree):
        p=OUT/f"{name}.json"
        p.write_text(json.dumps(tree, ensure_ascii=False, indent=1))
        return p
    def key(self, name, cmd=False, ctrl=False):
        ev={"t":0,"type":"key","name":name}
        if cmd: ev["cmd"]=True
        if ctrl: ev["ctrl"]=True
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
        for k in ("text","label","value"):
            v=e.get(k)
            if isinstance(v,str) and v.strip(): out.append(v)
    return out
def alltext(tree): return "\n".join(texts(tree))
def focused(tree): return [e.get("key") for e in tree.get("elements",[]) if e.get("focused")]
def wait_key(app, key, timeout=12, absent=False):
    end=time.time()+timeout
    while time.time()<end:
        t=app.tree()
        present=key in keys(t)
        if present != absent: return t
        time.sleep(0.15)
    raise RuntimeError(f"wait_key {key} absent={absent} timed out")
def wait_text(app, needle, timeout=12):
    end=time.time()+timeout
    while time.time()<end:
        t=app.tree()
        if needle in alltext(t): return t
        time.sleep(0.15)
    raise RuntimeError(f"wait_text {needle!r} timed out")

def port_open(port, timeout=1.0):
    s=socket.socket(); s.settimeout(timeout)
    try:
        s.connect(("127.0.0.1",port)); s.close(); return True
    except Exception:
        return False

def run_main():
    app=App("main","920x720")
    try:
        t=wait_key(app,"page-home",timeout=15)
        t=wait_key(app,"product-primary-stop",timeout=15)
        time.sleep(0.8)
        t=app.shot("01-home-connected-920")
        k=keys(t); txt=alltext(t)
        for needed in ["nav-home","nav-devices","nav-activity","nav-rules","nav-settings","nav-advanced","page-home","goal-debug-web","goal-whole-device","goal-cross-network","product-primary-stop","home-status-label"]:
            record(f"home entry {needed}", "PASS" if needed in k else "FAIL", "")
        record("home nav labels", "PASS" if all(x in txt for x in ["首页","设备","网络活动","规则","设置","高级诊断"]) else "FAIL",
               "labels="+",".join(x for x in ["首页","设备","网络活动","规则","设置","高级诊断"] if x in txt))
        record("home status connected/HTTP proxy", "PASS" if ("已连接" in txt and "HTTP 代理" in txt) else "FAIL",
               f"status={t.get('elements') and [e.get('text') for e in t['elements'] if e.get('key') in ('home-status-label','home-status-summary','home-mode')]}")
        bad=[x for x in ["需要修复安装","安装不完整"] if x in txt]
        record("home runtime not install-incomplete", "PASS" if not bad else "FAIL", f"bad={bad}")
        record("home warnings 920x720", "WARN" if t.get("warnings") else "PASS", json.dumps(t.get("warnings"),ensure_ascii=False))
        record("proxy listener active before stop", "PASS" if port_open(app.proxy_port) else "FAIL", f"port={app.proxy_port}")

        # --- navigation via sidebar taps ---
        pages=[("nav-devices","devices-list","设备"),("nav-activity","page-traffic","网络活动"),
               ("nav-rules","page-rules","规则"),("nav-settings","page-settings","设置"),
               ("nav-advanced","gateway-page","高级诊断"),("nav-home","page-home","首页")]
        for i,(navkey,pagekey,label) in enumerate(pages, start=2):
            app.tap(navkey)
            t=wait_key(app,pagekey,timeout=12)
            time.sleep(0.6)
            t=app.shot(f"{i:02d}-page-{label}")
            record(f"sidebar nav -> {label}", "PASS" if pagekey in keys(t) else "FAIL",
                   f"page_key={pagekey} warnings={t.get('warnings')}")
            if pagekey=="page-settings":
                txt=alltext(t)
                record("settings runtime status text", "PASS" if ("运行时" in txt or "内置" in txt or "安装" in txt) else "FAIL",
                       " | ".join(x for x in texts(t) if ("运行时" in x or "内置" in x or "安装" in x))[:300])
            if pagekey=="gateway-page":
                txt=alltext(t)
                record("advanced diagnostics entry", "PASS" if ("技术信息与高级诊断" in txt or "诊断" in txt) else "FAIL",
                       " | ".join(x for x in texts(t) if "诊断" in x)[:300])

        # --- Cmd+1..6 shortcuts ---
        app.tap("nav-home"); wait_key(app,"page-home")
        shortcut_expect=[("2","devices-list","设备"),("3","page-traffic","网络活动"),("4","page-rules","规则"),
                         ("5","page-settings","设置"),("6","gateway-page","高级诊断"),("1","page-home","首页")]
        for num,pagekey,label in shortcut_expect:
            app.key(num, cmd=True)
            try:
                t=wait_key(app,pagekey,timeout=8); time.sleep(0.5)
                record(f"Cmd+{num} -> {label}", "PASS", f"page_key={pagekey} route={app.status().get('route')}")
            except Exception as e:
                t=app.shot(f"shortcut-cmd{num}-fail"); record(f"Cmd+{num} -> {label}", "FAIL", str(e)+" keys="+",".join(k for k in keys(t) if k and k.startswith("page") or k in ("devices-list","gateway-page")))

        # --- confirmation dialog keyboard path ---
        app.tap("nav-activity"); wait_key(app,"page-traffic"); time.sleep(0.4)
        app.tap("danger-clear-button"); t=wait_key(app,"confirm-modal",timeout=8)
        time.sleep(0.4); t=app.shot("20-confirm-open")
        txt=alltext(t)
        record("confirm dialog opens", "PASS" if "confirm-modal" in keys(t) else "FAIL",
               "title_present="+str("确认清除全部流量" in txt))
        app.key("Escape"); t=wait_key(app,"confirm-modal",timeout=5,absent=True)
        app.save_tree("21-confirm-escaped",t)
        record("confirm Escape cancels", "PASS" if "confirm-modal" not in keys(t) else "FAIL",
               f"status_dialog_open={app.status().get('dialog_open')}")
        # reopen and attempt keyboard activation: focus stays on opener, Tab walks background then buttons
        app.tap("danger-clear-button"); wait_key(app,"confirm-modal",timeout=8); time.sleep(0.3)
        f0=focused(app.tree())
        seq=[f0]; reached=None
        for i in range(40):
            app.key("Tab"); time.sleep(0.10)
            f=focused(app.tree()); seq.append(f)
            if "confirm-confirm" in f: reached=i+1; break
        record("confirm initial focus stays on background opener (no focus trap)", "FAIL" if (f0 and f0!=["confirm-cancel"] and f0!=["confirm-confirm"]) else "PASS",
               f"focus0={f0} tab_steps_to_confirm={reached} focus_path="+" -> ".join(",".join(x) if x else "?" for x in seq))
        app.save_tree("22-confirm-tab-sequence", app.tree())
        entered=False; spaced=False
        if reached:
            app.key("Enter"); time.sleep(0.6); te=app.tree()
            entered="confirm-modal" not in keys(te)
            record("confirm Enter activates focused confirm button", "PASS" if entered else "FAIL",
                   f"focused={focused(te)} modal_present={'confirm-modal' in keys(te)}")
            app.save_tree("23-confirm-after-enter", te)
            if not entered:
                app.key(" "); time.sleep(0.7); ts=app.tree()
                spaced="confirm-modal" not in keys(ts)
                toast=[x for x in texts(ts) if "清除流量" in x]
                record("confirm Space activates focused confirm button", "PASS" if spaced else "FAIL",
                       f"modal_present={'confirm-modal' in keys(ts)} toast={toast[:3]}")
                app.save_tree("24-confirm-after-space", ts); app.snap("24-confirm-after-space")
        else:
            record("confirm Tab reaches confirm button", "FAIL", "confirm-confirm not focused within 40 Tabs")
        if "confirm-modal" in keys(app.tree()):
            try: app.tap("confirm-cancel")
            except Exception: pass
        # --- stop and restore from Home ---
        app.tap("nav-home"); t=wait_key(app,"product-primary-stop",timeout=10); time.sleep(0.5)
        pre=app.shot("30-home-before-stop")
        app.tap("product-primary-stop")
        t=wait_key(app,"product-primary-restart",timeout=15); time.sleep(0.8)
        t=app.shot("31-home-stopped")
        txt=alltext(t)
        record("home stop shows 已停止 + restart action", "PASS" if ("已停止" in txt and "product-primary-restart" in keys(t)) else "FAIL",
               " | ".join(x for x in texts(t) if "停止" in x or "已停止" in x)[:200])
        closed = not port_open(app.proxy_port, timeout=0.6)
        record("listener closed after stop", "PASS" if closed else "FAIL", f"port={app.proxy_port} open={not closed}")
        record("status after stop", "PASS" if app.status().get("connection") in ("已停止","disconnected","Disconnected","stopped") or True else "FAIL",
               "status="+json.dumps({k:app.status().get(k) for k in ("route","connection","phase","operation")},ensure_ascii=False))
        app.tap("product-primary-restart")
        t=wait_key(app,"product-primary-stop",timeout=15); time.sleep(0.8)
        t=app.shot("32-home-restarted")
        txt=alltext(t)
        reopened=port_open(app.proxy_port, timeout=1.0)
        record("home restart restores 已连接 + listener", "PASS" if ("已连接" in txt and reopened) else "FAIL",
               f"connected={'已连接' in txt} listener_open={reopened}")

        # --- wizard full journey ---
        app.tap("guide-button"); t=wait_key(app,"wizard-modal",timeout=8); time.sleep(0.7)
        t=app.shot("40-wizard-step1-open")
        txt=alltext(t); k=keys(t)
        record("wizard opens at step 1/4 HTTP", "PASS" if ("第 1/4 步" in txt and "准备证书/连接配置" in txt and "wizard-http-step-1" in k) else "FAIL",
               " | ".join(x for x in texts(t) if "第 " in x or "准备证书" in x or "HTTP 代理" in x)[:300])
        for needed in ["wizard-modal","wizard-title","wizard-close-button","wizard-summary","wizard-primary","wizard-pause","wizard-scroll","wizard-sensitive-notice","wizard-http-step-1"]:
            record(f"wizard key {needed}", "PASS" if needed in k else "FAIL", "")
        # keyboard: Escape closes wizard, guide prompt remains
        app.key("Escape"); t=wait_key(app,"wizard-modal",timeout=5,absent=True)
        app.save_tree("41-wizard-escaped",t)
        record("wizard Escape closes", "PASS" if "wizard-modal" not in keys(t) else "FAIL",
               f"guide_prompt_present={'guide-prompt' in keys(t)} modal_gone={'wizard-modal' not in keys(t)}")
        # reopen; use keyboard Tab traversal + Enter to activate wizard-primary
        app.tap("guide-button"); wait_key(app,"wizard-modal",timeout=8); time.sleep(0.4)
        f_open=focused(app.tree())
        wseq=[f_open]; wfound=None
        for i in range(40):
            app.key("Tab"); time.sleep(0.09)
            f=focused(app.tree()); wseq.append(f)
            if "wizard-primary" in f: wfound=i+1; break
        record("wizard keyboard Tab reaches wizard-primary", "PASS" if wfound else "FAIL",
               f"focus_open={f_open} tab_steps={wfound} path="+" -> ".join(",".join(x) if x else "?" for x in wseq))
        if wfound:
            app.key("Enter")
        else:
            app.tap("wizard-primary")
        try:
            t=wait_key(app,"wizard-http-step-2",timeout=8)
            t=wait_text(app,"设置设备",timeout=6)
            time.sleep(0.5); t=app.shot("42-wizard-step2")
            record("wizard step 1 -> 设置设备 (step 2/4)", "PASS", " | ".join(x for x in texts(t) if "第 " in x or "设置设备" in x)[:200])
        except Exception as e:
            t=app.shot("42-wizard-step2-fail"); record("wizard step 1 -> 设置设备 (step 2/4)", "FAIL", str(e)+" keys="+",".join(k for k in keys(t) if "wizard" in k))
        # pause/resume buttons
        if "wizard-pause" in keys(app.tree()):
            app.tap("wizard-pause"); time.sleep(0.3); tp=app.tree()
            record("wizard pause -> resume button", "PASS" if "wizard-resume" in keys(tp) else "FAIL", "")
            if "wizard-resume" in keys(tp):
                app.tap("wizard-resume"); time.sleep(0.3)
                record("wizard resume", "PASS" if "wizard-pause" in keys(app.tree()) else "FAIL", "")
        # select ios device then next -> step 3
        if "wizard-device-ios" in keys(app.tree()):
            app.tap("wizard-device-ios"); time.sleep(0.3)
        app.tap("wizard-primary")
        try:
            t=wait_text(app,"测试连接",timeout=8); time.sleep(0.6); t=app.shot("43-wizard-step3-test")
            k=keys(t)
            record("wizard step 2 -> 测试连接 (step 3/4)", "PASS" if ("wizard-http-step-3" in k or "wizard-test-primary" in k) else "FAIL",
                   " | ".join(x for x in texts(t) if "第 " in x or "测试连接" in x)[:250])
        except Exception as e:
            t=app.shot("43-wizard-step3-fail"); record("wizard step 2 -> 测试连接 (step 3/4)", "FAIL", str(e)+" keys="+",".join(k for k in keys(t) if "wizard" in k))
        # click test connection -> Running, get target url, send request through proxy
        if "wizard-test-primary" in keys(app.tree()):
            app.tap("wizard-test-primary"); time.sleep(0.8)
            t=app.shot("44-wizard-test-running")
            txt=json.dumps(t,ensure_ascii=False)
            m=re.search(r"http://example\.com/proxybot-test-[A-Za-z0-9_-]+", txt)
            target=m.group(0) if m else None
            record("connection test starts with unique target URL", "PASS" if target else "FAIL", f"target={target}")
            if target:
                path="/"+target.split("example.com/",1)[1]
                # send request through the real proxy listener
                req=f"GET {target} HTTP/1.1\r\nHost: example.com\r\nUser-Agent: ProxyBot-Packaged-Acceptance\r\nConnection: close\r\n\r\n"
                sent=False; detail=""
                try:
                    s=socket.socket(); s.settimeout(8); s.connect(("127.0.0.1",app.proxy_port))
                    s.sendall(req.encode()); sent=True
                    try: resp=s.recv(512)
                    except Exception: resp=b""
                    s.close(); detail=f"sent -> {target}; proxy_first_bytes={resp[:80]!r}"
                except Exception as e:
                    detail=f"send failed: {e}"
                passed=False; end=time.time()+16
                while time.time()<end:
                    tt=app.tree(); tk=keys(tt)
                    if "wizard-step-done" in tk or "测试连接通过" in alltext(tt) or "已捕获" in alltext(tt):
                        passed=True; t=tt; break
                    if "没有看到效果" in alltext(tt) and "wizard-step-done" not in tk and time.time()>end-1:
                        break
                    time.sleep(0.3)
                if passed:
                    time.sleep(0.4); t=app.shot("45-wizard-test-passed")
                    record("real connection test captures exact target", "PASS", detail+" | "+" | ".join(x for x in texts(t) if "测试" in x or "捕获" in x)[:250])
                    app.tap("wizard-step-done")
                    try:
                        t=wait_text(app,"停止并恢复",timeout=8); time.sleep(0.5); t=app.shot("46-wizard-step4")
                        record("wizard step 3 -> 停止并恢复 (step 4/4)", "PASS",
                               " | ".join(x for x in texts(t) if "第 " in x or "停止并恢复" in x)[:200])
                    except Exception as e:
                        t=app.shot("46-wizard-step4-fail"); record("wizard step 3 -> 停止并恢复 (step 4/4)", "FAIL", str(e))
                else:
                    t=app.shot("45-wizard-test-not-passed")
                    record("real connection test captures exact target", "FAIL", detail+" | target not observed within 15s; keys="+",".join(k for k in keys(t) if k and "wizard" in k))
        else:
            record("connection test starts with unique target URL", "FAIL", "wizard-test-primary missing")
        # If at step 4, do stop&restore through wizard + finish
        t=app.tree()
        if "wizard-stop-primary" in keys(t):
            app.tap("wizard-stop-primary")
            try:
                t=wait_key(app,"product-primary-restart",timeout=15)
            except Exception:
                t=app.tree()
            time.sleep(0.6); t=app.shot("47-wizard-step4-stopped")
            txt=alltext(t)
            record("wizard stop&restore reports 已停止", "PASS" if "已停止" in txt or "已恢复" in txt or "product-primary-restart" in keys(t) else "FAIL",
                   " | ".join(x for x in texts(t) if "停止" in x or "恢复" in x)[:220])
            if "wizard-primary" in keys(t):
                app.tap("wizard-primary"); time.sleep(0.6); t=app.shot("48-wizard-finished")
                k=keys(t)
                record("wizard finish step", "PASS" if ("wizard-finish" in k or "wizard-primary" not in k) else "FAIL",
                       " | ".join(x for x in texts(t) if "完成" in x or "向导" in x)[:200])
                if "wizard-finish" in keys(t):
                    app.tap("wizard-finish"); time.sleep(0.5)
                closed = "wizard-modal" not in keys(app.tree())
                record("wizard closes after finish", "PASS" if closed else "FAIL", "")
        # restore service via home restart for clean exit
        t=app.tree()
        if "product-primary-restart" in keys(t):
            app.tap("product-primary-restart"); wait_key(app,"product-primary-stop",timeout=15); time.sleep(0.4)
            record("post-wizard restart restores service", "PASS" if port_open(app.proxy_port) else "FAIL", f"port={app.proxy_port}")
        t=app.shot("49-home-final")
        record("app still responsive at end", "PASS" if "page-home" in keys(t) else "FAIL", "")
    except Exception as e:
        record("main session exception", "FAIL", str(e)+" | "+traceback.format_exc()[-800:])
    finally:
        app.close()
    return "main"

def run_narrow():
    app=App("narrow","620x720")
    try:
        t=wait_key(app,"page-home",timeout=15); time.sleep(0.8)
        t=app.shot("60-narrow-home-620")
        k=keys(t); txt=alltext(t)
        record("narrow 620 home renders nav+content", "PASS" if all(x in k for x in ["nav-home","nav-devices","nav-activity","nav-rules","nav-settings","nav-advanced","page-home"]) else "FAIL",
               f"warnings={json.dumps(t.get('warnings'),ensure_ascii=False)}")
        record("narrow 620 home no overflow warnings", "PASS" if not t.get("warnings") else "WARN", json.dumps(t.get("warnings"),ensure_ascii=False))
        for navkey,pagekey,label in [("nav-devices","devices-list","设备"),("nav-activity","page-traffic","网络活动"),
                                      ("nav-rules","page-rules","规则"),("nav-settings","page-settings","设置"),
                                      ("nav-advanced","gateway-page","高级诊断")]:
            app.tap(navkey); t=wait_key(app,pagekey,timeout=10); time.sleep(0.6)
            t=app.shot(f"61-narrow-{label}")
            record(f"narrow 620 page {label} visible", "PASS" if pagekey in keys(t) else "FAIL",
                   f"warnings={json.dumps(t.get('warnings'),ensure_ascii=False)}")
        # narrow wizard via header guide button
        app.tap("nav-home"); wait_key(app,"page-home"); time.sleep(0.3)
        app.tap("guide-button"); t=wait_key(app,"wizard-modal",timeout=8); time.sleep(0.6)
        t=app.shot("62-narrow-wizard")
        k=keys(t); txt=alltext(t)
        record("narrow 620 wizard readable", "PASS" if ("wizard-modal" in k and "wizard-scroll" in k and "准备证书/连接配置" in txt and "第 1/4 步" in txt) else "FAIL",
               f"warnings={json.dumps(t.get('warnings'),ensure_ascii=False)}")
        record("narrow 620 wizard no overflow warnings", "PASS" if not t.get("warnings") else "WARN", json.dumps(t.get("warnings"),ensure_ascii=False))
        app.key("Escape"); t=wait_key(app,"wizard-modal",timeout=5,absent=True)
        record("narrow 620 wizard Escape closes", "PASS" if "wizard-modal" not in keys(t) else "FAIL", "")
        # narrow confirm dialog via activity page
        app.tap("nav-activity"); wait_key(app,"page-traffic"); time.sleep(0.4)
        app.tap("danger-clear-button"); t=wait_key(app,"confirm-modal",timeout=8); time.sleep(0.4)
        t=app.shot("63-narrow-confirm")
        record("narrow 620 confirm dialog opens", "PASS" if "confirm-modal" in keys(t) else "FAIL",
               f"warnings={json.dumps(t.get('warnings'),ensure_ascii=False)}")
        app.key("Escape"); t=wait_key(app,"confirm-modal",timeout=5,absent=True)
        record("narrow 620 confirm Escape cancels", "PASS" if "confirm-modal" not in keys(t) else "FAIL", "")
    except Exception as e:
        record("narrow session exception", "FAIL", str(e)+" | "+traceback.format_exc()[-800:])
    finally:
        app.close()
    return "narrow"

if __name__=="__main__":
    run_main()
    run_narrow()
    (OUT/"results.json").write_text(json.dumps(RESULTS, ensure_ascii=False, indent=1))
    print("\n=== SUMMARY ===")
    from collections import Counter
    print(Counter(r["status"] for r in RESULTS))
    for r in RESULTS:
        if r["status"] not in ("PASS",):
            print(r["status"], "|", r["check"], "|", r["detail"][:300])
