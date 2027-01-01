import json, os, sys, time, importlib.util
spec=importlib.util.spec_from_file_location("drv","/tmp/min95-96-verify-1798805913/live_driver.py")
drv=importlib.util.module_from_spec(spec); spec.loader.exec_module(drv)
def step_line(t):
    for x in drv.texts(t):
        if "第 " in x and "/4 步" in x: return x
    return "?"
app=drv.App("wizard-probe","920x720")
try:
    drv.wait_key(app,"page-home",timeout=15); drv.wait_key(app,"product-primary-stop",timeout=15); time.sleep(1.0)
    app.tap("guide-button"); drv.wait_key(app,"wizard-modal",timeout=8); time.sleep(0.5)
    t=app.tree(); print("open:", step_line(t), "| primary:", "wizard-primary" in drv.keys(t))
    # focus wizard-primary via Tab and Enter
    for i in range(20):
        if "wizard-primary" in drv.focused(app.tree()): break
        app.key("Tab"); time.sleep(0.08)
    app.key("Enter"); time.sleep(0.8)
    t=app.tree(); print("after Enter step1-2:", step_line(t), "| primary:", "wizard-primary" in drv.keys(t), "| focused:", drv.focused(t))
    app.save_tree("80-wizard-step2", t); app.snap("80-wizard-step2")
    # at step 2 check readiness info texts
    print("   device texts:", [x for x in drv.texts(t) if "设备" in x][:6])
    if "wizard-primary" in drv.keys(t):
        app.tap("wizard-primary"); time.sleep(0.9)
        t=app.tree(); print("after tap wizard-primary (step2):", step_line(t), "| focused:", drv.focused(t))
        app.save_tree("81-wizard-after-step2-tap", t)
    if "wizard-primary" in drv.keys(app.tree()):
        # try keyboard again: focus primary then Space
        for i in range(20):
            if "wizard-primary" in drv.focused(app.tree()): break
            app.key("Tab"); time.sleep(0.08)
        print("   focused now:", drv.focused(app.tree()))
        app.key(" "); time.sleep(0.9)
        t=app.tree(); print("after Space on wizard-primary:", step_line(t), "| focused:", drv.focused(t))
        app.save_tree("82-wizard-after-space", t); app.snap("82-wizard-after-space")
    # inspect footer keys and any disabled markers
    t=app.tree()
    for e in t["elements"]:
        if e.get("key") in ("wizard-primary","wizard-back","wizard-pause","wizard-retry","wizard-device-ios"):
            print("  el", e.get("key"), {k:e.get(k) for k in ("role","label","focused","focusable","inert","opacity","disabled") if k in e})
finally:
    app.close()
