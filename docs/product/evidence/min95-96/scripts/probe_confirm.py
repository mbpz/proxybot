import json, os, sys, time, importlib.util
spec=importlib.util.spec_from_file_location("drv","/tmp/min95-96-verify-1798805913/live_driver.py")
drv=importlib.util.module_from_spec(spec); spec.loader.exec_module(drv)
app=drv.App("confirm-probe","920x720")
try:
    drv.wait_key(app,"page-home",timeout=15); drv.wait_key(app,"product-primary-stop",timeout=15); time.sleep(1.0)
    app.tap("nav-activity"); drv.wait_key(app,"page-traffic"); time.sleep(0.4)
    def open_dialog():
        app.tap("danger-clear-button"); t=drv.wait_key(app,"confirm-modal"); time.sleep(0.4); return t
    def tab_to(target, limit=40):
        for i in range(limit):
            if target in drv.focused(app.tree()): return True
            app.key("Tab"); time.sleep(0.1)
        return target in drv.focused(app.tree())
    open_dialog()
    print("open: focused=", drv.focused(app.tree()))
    app.key("Escape"); time.sleep(0.4)
    print("after Escape: modal_present=", "confirm-modal" in drv.keys(app.tree()))
    open_dialog()
    print("reopen focused=", drv.focused(app.tree()))
    if tab_to("confirm-cancel"):
        app.key("Enter"); time.sleep(0.6)
        t=app.tree(); print("Enter on confirm-cancel: modal_present=", "confirm-modal" in drv.keys(t), "focused=", drv.focused(t))
        app.save_tree("72-confirm-cancel-enter", t)
    if "confirm-modal" not in drv.keys(app.tree()): open_dialog()
    if tab_to("confirm-confirm"):
        t_before=app.tree()
        print("focused before confirm keys=", drv.focused(t_before), "modal=", "confirm-modal" in drv.keys(t_before))
        app.key(" "); time.sleep(0.7)
        t=app.tree(); print("after Space-text: modal_present=", "confirm-modal" in drv.keys(t), "focused=", drv.focused(t), "toast=", [x for x in drv.texts(t) if "清除" in x][:6])
        app.save_tree("73-confirm-confirm-space", t)
        if "confirm-modal" in drv.keys(t):
            app.key("Enter"); time.sleep(0.8)
            t=app.tree(); print("after Enter: modal_present=", "confirm-modal" in drv.keys(t), "focused=", drv.focused(t), "toast=", [x for x in drv.texts(t) if "清除" in x][:8])
            app.save_tree("74-confirm-confirm-enter", t); app.snap("74-confirm-confirm-enter")
        if "confirm-modal" in drv.keys(t):
            app.tap("confirm-confirm"); time.sleep(0.9)
            t=app.tree(); print("after mouse tap confirm: modal_present=", "confirm-modal" in drv.keys(t), "toast=", [x for x in drv.texts(t) if "清除" in x][:8], "empty=", "traffic-empty" in drv.keys(t))
            app.save_tree("75-confirm-mouse-confirm", t)
    else:
        print("confirm-confirm unreachable")
    # Also test space on wizard-primary keyboard path
finally:
    app.close()
