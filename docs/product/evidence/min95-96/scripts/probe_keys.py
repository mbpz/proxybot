import json, os, sys, time
sys.path.insert(0,"/tmp/min95-96-verify-1798805913")
import importlib.util
spec=importlib.util.spec_from_file_location("drv","/tmp/min95-96-verify-1798805913/live_driver.py")
drv=importlib.util.module_from_spec(spec)
# avoid running __main__
import types
spec.loader.exec_module(drv)
app=drv.App("keys-probe","920x720")
out=[]
try:
    drv.wait_key(app,"page-home",timeout=15); drv.wait_key(app,"product-primary-stop",timeout=15); time.sleep(1.0)
    app.tap("nav-activity"); drv.wait_key(app,"page-traffic"); time.sleep(0.4)
    app.tap("danger-clear-button"); drv.wait_key(app,"confirm-modal"); time.sleep(0.4)
    seq=[drv.focused(app.tree())]
    reached=None
    for i in range(40):
        app.key("Tab"); time.sleep(0.12)
        f=drv.focused(app.tree()); seq.append(f)
        if "confirm-confirm" in f: reached=i+1; break
    print("confirm tab sequence (len=%d, reached_confirm_at=%s):"%(len(seq),reached))
    print(" -> ".join(",".join(x) if x else "?" for x in seq))
    if reached:
        before=drv.keys(app.tree())
        app.key("Enter"); time.sleep(0.6)
        after=drv.keys(app.tree())
        print("Enter on confirm-confirm: dialog_gone=", "confirm-modal" not in after, "status_dialog_open=", app.status().get("dialog_open"))
        app.save_tree("70-confirm-keyboard-confirm", app.tree()); app.snap("70-confirm-keyboard-confirm")
    else:
        print("confirm-confirm never focused via Tab")
        app.save_tree("70-confirm-keyboard-not-reached", app.tree()); app.snap("70-confirm-keyboard-not-reached")
    # cleanup if dialog still open
    if "confirm-modal" in drv.keys(app.tree()):
        app.tap("confirm-cancel"); time.sleep(0.3)
    # wizard focus traversal
    app.tap("nav-home"); drv.wait_key(app,"page-home"); time.sleep(0.3)
    app.tap("guide-button"); drv.wait_key(app,"wizard-modal"); time.sleep(0.6)
    seq=[]; reached_primary=None; reached_close=None
    f0=drv.focused(app.tree()); seq.append(f0)
    for i in range(50):
        app.key("Tab"); time.sleep(0.10)
        f=drv.focused(app.tree()); seq.append(f)
        if "wizard-primary" in f and reached_primary is None: reached_primary=i+1
        if "wizard-close-button" in f and reached_close is None: reached_close=i+1
        if reached_primary and reached_close: break
    print("wizard tab sequence (len=%d, primary_at=%s, close_at=%s):"%(len(seq),reached_primary,reached_close))
    print(" -> ".join(",".join(x) if x else "?" for x in seq))
    # try Enter on wizard-primary: focus it by tabbing from current
    if "wizard-primary" not in drv.focused(app.tree()):
        for i in range(50):
            if "wizard-primary" in drv.focused(app.tree()): break
            app.key("Tab"); time.sleep(0.08)
    if "wizard-primary" in drv.focused(app.tree()):
        app.key("Enter"); time.sleep(0.7)
        t=app.tree()
        print("Enter on wizard-primary: step2_present=", "wizard-http-step-2" in drv.keys(t), "modal=", "wizard-modal" in drv.keys(t))
        app.save_tree("71-wizard-keyboard-enter", t); app.snap("71-wizard-keyboard-enter")
    else:
        print("wizard-primary not reachable by Tab")
        app.save_tree("71-wizard-keyboard-not-reached", app.tree())
finally:
    app.close()
