"""XTest driver. Only use via systemd_smoke.py inside a private Xvfb."""
import ctypes as c
import os
from pathlib import Path
import subprocess as sp
import time
import tempfile
import selectors
import sys
from PIL import ImageGrab


def exercise_gui(manager,args,system,field,cli,ready,saved,a,b):
    if os.environ.get("UNPM_TEST_XVFB")!="1" or not os.environ["DISPLAY"].startswith(":"):
        raise RuntimeError("requires private Xvfb")
    output=Path(tempfile.mkdtemp(prefix="gui-",dir=Path("target")))
    print("screenshots",output)
    x=c.CDLL("libX11.so.6")
    xt=c.CDLL("libXtst.so.6")
    x.XOpenDisplay.restype=c.c_void_p
    d=c.c_void_p(x.XOpenDisplay(None))
    if not d:
        raise RuntimeError("no display")
    root=Path(args[0])
    proc=sp.Popen([manager,"gui",*args])
    def check(ok,why):
        if not ok:
            raise RuntimeError(why)
    def image():
        check(proc.poll() is None,"window closed")
        return ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).crop((0,0,1000,640))
    def snap(name):
        image().save(output/(name+".png"))
    def wait(pred,why):
        for _ in range(120):
            if pred():
                return
            time.sleep(.1)
        raise RuntimeError(why)
    def click(px,py):
        xt.XTestFakeMotionEvent(d,-1,px,py,0)
        x.XSync(d,0)
        time.sleep(.08)
        for value in [1,0]:
            xt.XTestFakeButtonEvent(d,1,value,0)
            x.XSync(d,0)
            time.sleep(.06)
        time.sleep(.36)
    def mode():
        return cli("ops","operator","status")["mode"]
    def start():
        click(850,279)
        pid=ready("0")
        time.sleep(.5)
        return pid
    def resume():
        check(mode()=="draining","intake not paused")
        check("INTAKE_PAUSED" in cli("alice","ask","bob","test",ok=False)["error"],"accepted")
        click(693,279)
        wait(lambda:mode()=="open","resume")
    try:
        wait(lambda:image().getpixel((807,277))[:3]==(130,227,204),"no start button")
        snap("stopped")
        pid=start()
        check(mode()=="open","initial intake")
        snap("running")
        click(850,279)
        click(608,498)
        check(field("MainPID")==pid and mode()=="open","cancel")
        print("PASS GUI start + cancelled stop",pid)
        click(830,486)
        system("kill","--kill-whom=main","--signal=TERM")
        new=ready(pid)
        click(820,495)
        time.sleep(.5)
        check(field("MainPID")==new and mode()=="open" and os.readlink(root/"current").endswith(a),"stale action")
        snap("stale")
        print("PASS GUI stale invocation rejected",new)
        rid=cli("alice","ask","bob","hello")["id"]
        click(881,54)
        snap("pending")
        click(830,486)
        click(820,495)
        check(field("MainPID")==new and mode()=="open","pending action")
        cli("bob","ack",rid)
        cli("bob","reply",rid,"ok")
        check(cli("alice","get",rid)["answer"]=="ok","missing reply")
        click(881,54)
        click(830,486)
        snap("confirm")
        click(820,495)
        pid=ready(new)
        time.sleep(.6)
        check(os.readlink(root/"current")=="un-agent-link-"+b,"version")
        check(cli("alice","get",rid)["answer"]=="ok","lost reply")
        snap("paused")
        resume()
        snap("resumed")
        print("PASS GUI pending refusal + update + retained reply + explicit resume",pid)
        click(850,279)
        click(820,495)
        wait(lambda:field("MainPID")=="0","stop")
        time.sleep(1)
        check(field("MainPID")=="0","restarted")
        click(830,486)
        snap("offline")
        click(820,495)
        wait(lambda:os.readlink(root/"current")=="un-agent-link-"+a,"offline switch")
        check(field("MainPID")=="0","unexpected launch")
        print("PASS offline rollback while stopped")
        time.sleep(.5)
        last=start()
        resume()
        check(all(f.read_bytes()==v for f,v in saved.items()),"config/key changed")
        print("PASS GUI stop + start + resume + config and keys",last)
        if "--interrupt" in sys.argv:
            # Must use the same rehearsal executable as the unit, including its absolute path.
            child=sp.Popen([manager,"agent-update",*args,b],stdout=sp.PIPE,bufsize=0,
                           env=dict(os.environ,UNPM_PAUSE_AT="before"))
            try:
                with selectors.DefaultSelector() as sel:
                    sel.register(child.stdout,selectors.EVENT_READ)
                    while True:
                        check(sel.select(20),"pause timeout")
                        line=child.stdout.readline()
                        check(line,"rehearsal build required")
                        if line.strip()==b"PAUSED before":
                            break
            finally:
                if child.poll() is None:
                    child.kill()
                child.wait(timeout=8)
            check(child.returncode==-9 and field("MainPID")=="0","interrupt")
            click(881,54)
            snap("recovery")
            click(850,279)
            click(820,495)
            ready(last)
            time.sleep(.5)
            check(os.readlink(root/"current")=="un-agent-link-"+a,"unexpected commit")
            resume()
            check(cli("alice","get",rid)["answer"]=="ok","lost reply after recovery")
            print("PASS GUI interrupted before commit + recover + resume")
    except Exception:
        if proc.poll() is None:
            snap("failure")
        raise
    finally:
        proc.terminate()
        proc.wait(timeout=10)
        x.XCloseDisplay(d)
