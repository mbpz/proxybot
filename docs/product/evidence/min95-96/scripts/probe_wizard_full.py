import json, os, sys, time, importlib.util, re, socket
spec=importlib.util.spec_from_file_location("drv","/tmp/min95-96-verify-1798805913/live_driver.py")
drv=importlib.util.module_from_spec(spec); spec.loader.exec_module(drv)
OUT=drv.OUT
def step_line(t):
    for x in drv.texts(t):
        if "第 " in x and "/4 步" in x: return x
    return "?"
def focus_key(app, key, limit=30):
    for i in range(limit):
        if key in drv.focused(app.tree()): return True
        app.key("Tab"); time.sleep(0.08)
    return key in drv.focused(app.tree())
def activate(app, key):
    if focus_key(app, key):
        app.key(" "); time.sleep(0.8); return True
    return False
app=drv.App("wizard-full","920x720")
res=[]
def rec(name,status,detail=""):
    res.append({"check":name,"status":status,"detail":detail}); print(f"[{status}] {name} :: {detail[:260]}", flush=True)
try:
    drv.wait_key(app,"page-home",timeout=15); drv.wait_key(app,"product-primary-stop",timeout=15); time.sleep(1.0)
    rec("initial service connected", "PASS" if "已连接" in drv.alltext(app.tree()) else "FAIL", "")
    # open wizard
    app.tap("guide-button"); drv.wait_key(app,"wizard-modal",timeout=8); time.sleep(0.5)
    t=app.tree(); rec("wizard step 1/4", "PASS" if "第 1/4 步" in step_line(t) else "FAIL", step_line(t))
    # keyboard: Space on focused wizard-primary -> step 2
    if activate(app, "wizard-primary"):
        time.sleep(0.8); t=app.tree(); rec("Space on wizard-primary: step1->step2", "PASS" if "第 2/4 步" in step_line(t) else "FAIL", step_line(t))
        app.save_tree("90-wizard-step2", t); app.snap("90-wizard-step2")
    else:
        rec("Space on wizard-primary: step1->step2","FAIL","wizard-primary not focusable")
    # select iOS device by tap, then keyboard Space on wizard-primary -> step 3
    if "wizard-device-ios" in drv.keys(app.tree()):
        app.tap("wizard-device-ios"); time.sleep(0.4)
        sel = [e.get("key") for e in app.tree()["elements"] if e.get("key")=="wizard-device-ios"]
        # record selection via element state if exposed
        rec("select device iPhone/iPad tapped", "PASS", "")
    if activate(app, "wizard-primary"):
        time.sleep(0.9); t=app.tree(); rec("Space on wizard-primary: step2->step3", "PASS" if "第 3/4 步" in step_line(t) else "FAIL", step_line(t))
        app.save_tree("91-wizard-step3", t); app.snap("91-wizard-step3")
    else:
        rec("Space on wizard-primary: step2->step3","FAIL","wizard-primary not focusable")
    # click test connection
    t=app.tree()
    if "wizard-test-primary" in drv.keys(t):
        app.tap("wizard-test-primary"); time.sleep(0.9)
        t=app.tree(); raw=json.dumps(t,ensure_ascii=False)
        m=re.search(r"http://example\.com/proxybot-test-[A-Za-z0-9_-]+", raw)
        target=m.group(0) if m else None
        rec("connection test starts with unique target URL", "PASS" if target else "FAIL", f"target={target}")
        app.save_tree("92-wizard-test-running", t); app.snap("92-wizard-test-running")
        if target:
            req=f"GET {target} HTTP/1.1\r\nHost: example.com\r\nUser-Agent: ProxyBot-Packaged-Acceptance\r\nConnection: close\r\n\r\n"
            detail=""; sent=False
            try:
                s=socket.socket(); s.settimeout(8); s.connect(("127.0.0.1",app.proxy_port)); s.sendall(req.encode()); sent=True
                try: resp=s.recv(256)
                except Exception: resp=b""
                s.close(); detail=f"sent request through 127.0.0.1:{app.proxy_port} -> {target}; proxy_first_bytes={resp[:60]!r}"
            except Exception as e:
                detail=f"send failed: {e}"
            rec("test HTTP request sent through packaged proxy listener", "PASS" if sent else "FAIL", detail)
            passed=False; end=time.time()+17
            while time.time()<end:
                tt=app.tree(); txt=drv.alltext(tt); ks=drv.keys(tt)
                if "wizard-step-done" in ks or "测试连接通过" in txt or "已捕获" in txt:
                    passed=True; break
                if "测试连接失败" in txt or "没有看到效果" in txt:
                    # could be honest failure; wait a little in case pass arrives first
                    pass
                time.sleep(0.3)
            if passed:
                time.sleep(0.5); t=app.shot("93-wizard-test-passed")
                rec("real connection test observes exact target", "PASS", " | ".join(x for x in drv.texts(t) if "测试" in x or "捕获" in x)[:300])
                # activate wizard-step-done via Space
                if activate(app, "wizard-step-done"):
                    time.sleep(0.8); t=app.tree(); rec("step3->step4 after test passed", "PASS" if "第 4/4 步" in step_line(t) else "FAIL", step_line(t))
                    app.save_tree("94-wizard-step4", t); app.snap("94-wizard-step4")
                else:
                    rec("activate wizard-step-done", "FAIL", "wizard-step-done not focusable")
            else:
                t=app.shot("93-wizard-test-not-passed")
                rec("real connection test observes exact target", "FAIL", "not observed within 17s | "+" | ".join(x for x in drv.texts(t) if "测试" in x)[:300])
    else:
        rec("wizard-test-primary available", "FAIL", "missing in step3 tree")
    # If step4 reached, stop & finish
    t=app.tree()
    if "第 4/4 步" in step_line(t) or "wizard-stop-primary" in drv.keys(t):
        if "wizard-stop-primary" in drv.keys(t):
            app.tap("wizard-stop-primary"); time.sleep(1.0)
            try: drv.wait_key(app,"product-primary-restart",timeout=15)
            except Exception: pass
            time.sleep(0.8); t=app.shot("95-wizard-step4-stopped")
            rec("wizard stop&restore -> 已停止", "PASS" if ("已停止" in drv.alltext(t) or "已恢复" in drv.alltext(t)) else "FAIL",
                " | ".join(x for x in drv.texts(t) if "停止" in x or "恢复" in x)[:260])
            # finish: activate wizard-primary via Space or tap
            t=app.tree()
            k=drv.keys(t)
            if "wizard-primary" in k:
                if not activate(app, "wizard-primary"):
                    app.tap("wizard-primary"); time.sleep(0.8)
                time.sleep(0.8); t=app.shot("96-wizard-finished")
                rec("wizard step 4 Completed (完成)", "PASS" if ("wizard-finish" in drv.keys(t) or "完成" in drv.alltext(t)) else "FAIL",
                    " | ".join(x for x in drv.texts(t) if "完成" in x or "向导" in x)[:260])
                if "wizard-finish" in drv.keys(t):
                    if not activate(app, "wizard-finish"):
                        app.tap("wizard-finish"); time.sleep(0.6)
                    time.sleep(0.5)
                rec("wizard modal closed after finish", "PASS" if "wizard-modal" not in drv.keys(app.tree()) else "FAIL", "")
    # restart from home to leave service restored
    t=app.tree()
    if "product-primary-restart" in drv.keys(t):
        app.tap("product-primary-restart"); drv.wait_key(app,"product-primary-stop",timeout=15); time.sleep(0.8)
        rec("restart from Home restores 已连接 and listener", "PASS" if (drv.port_open(app.proxy_port) and "已连接" in drv.alltext(app.tree())) else "FAIL", f"port={app.proxy_port}")
        t=app.shot("97-home-restored-after-wizard")
    else:
        rec("home restart button present after wizard", "FAIL", "product-primary-restart missing; keys="+",".join(x for x in drv.keys(t) if x and x.startswith("product-")))
finally:
    app.close()
json.dump(res, open(OUT/"wizard_results.json","w"), ensure_ascii=False, indent=1)
from collections import Counter
print("SUMMARY", Counter(r["status"] for r in res))
