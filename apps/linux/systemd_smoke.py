"""Only temporary user units and local IPC. Requires the two pinned Linux test archives."""
import hashlib
import json
import os
from pathlib import Path
import selectors
import subprocess as sp
import sys
import tempfile
import time

A, B = "0.2.0-alpha.1", "0.2.0-alpha.2"
pins = {A:"4fc1e2e5313e0182e4700e356d378c12ab69f72729fdfb8f8454bc83236d7074",
        B:"bb38e7613cf04c9746f57a36b5755dda822a77a4665f8ee72ff299ba5924f93f"}


def require(condition, why):
    if not condition:
        raise RuntimeError(why)


def repack(base, manager, root, source, version):
    import tarfile
    name = f"un-agent-link-{version}-linux-x86_64.tar.gz"
    require(hashlib.sha256(source.read_bytes()).hexdigest()==pins[version],"source mismatch")
    catalog=base/"unpm-catalog.toml"
    catalog.write_text("""schema=2
id="un-agent-link"
name="UN-AgentLink"
summary={ja="ローカル試験",en="Local test"}
description={ja="常設サービス試験用",en="Service integration test"}
[platform.linux-x86_64]
package-schema=1
directory="UN-AgentLink"
launch="managed"
files=["un-agent-link","ual-ops","LICENSE","README.md","THIRD_PARTY_NOTICES.md"]
executables=["un-agent-link","ual-ops"]
""")
    with tarfile.open(source) as src:
        src.extractall(base,filter="data")
    stage=base/f"un-agent-link-{version}"
    single="--single" in sys.argv and version==B
    if single:
        (stage/"ual-ops").unlink()
        catalog.write_text(catalog.read_text().replace(',"ual-ops"',''))
    outputs=[]
    for i in (1,2):
        out=base/f"packages-{i}"
        out.mkdir(exist_ok=True)
        report=sp.check_output([manager,"catalog-build",catalog,version,stage,out],text=True)
        archive=out/name
        digest=hashlib.sha256(archive.read_bytes()).hexdigest()
        require(report.split()[0]==digest,"builder digest")
        outputs.append(digest)
    require(outputs[0]==outputs[1],"nondeterministic package")
    with tarfile.open(source) as src, tarfile.open(archive) as built:
        require([n for n in src.getnames() if not single or not n.endswith("/ual-ops")]==built.getnames(),"members")
        for item in src:
            if single and item.name.endswith("/ual-ops"):
                continue
            new=built.getmember(item.name)
            require(new.mode==item.mode and new.isfile() and new.mtime==0,"metadata")
            require(src.extractfile(item).read()==built.extractfile(new).read(),"content")
    sp.run([manager,"catalog-check",catalog,version,archive],check=True)
    sp.run([manager,"catalog-stage",root,catalog,version,archive,digest],check=True)
    print("PASS two deterministic builds, contents, modes, staging",version,digest)


def exercise(base, manager, packages, injector):
    root, state = base/"install", base/"state"
    for d in (root, state):
        d.mkdir(mode=0o700)
    args = [str(root),str(state),"alice","ops"]
    key = hashlib.sha256(json.dumps(args,separators=(",",":")).encode()).hexdigest()
    unit = "unpm-ual-"+key[:24]+".service"
    print("unit",unit)
    def system(*argv):
        return sp.check_output(["systemctl","--user",*argv,unit],text=True,timeout=20).strip()
    def field(name):
        return system("show","-p",name,"--value")
    def ctl(cmd,*extra,fail=None):
        p=sp.run([manager,"agent-"+cmd,*args,*extra],capture_output=True,text=True,timeout=90)
        if fail:
            require(p.returncode and fail in p.stderr,p.stderr or "expected rejection")
        else:
            require(p.returncode==0,p.stderr)
            print(cmd,p.stdout.strip())
    def cli(actor,*argv,ok=True):
        p=sp.run([root/"current/un-agent-link","--config",actor,*argv],
                 cwd=state,stdin=sp.DEVNULL,capture_output=True,timeout=8)
        require((p.returncode==0)==ok,"CLI "+argv[0])
        return json.loads(p.stdout)
    def ready(old):
        for _ in range(200):
            pid=field("MainPID")
            if pid not in ("0",old) and (state/"ual.sock").is_socket():
                if Path("/proc",pid,"exe").resolve()==(root/"current/un-agent-link").resolve():
                    cli("alice","list")
                    return pid
            time.sleep(.04)
        raise RuntimeError("daemon not ready")
    def accept(v,old):
        pid=ready(old)
        require(os.readlink(root/"current")=="un-agent-link-"+v,"wrong version")
        require("INTAKE_PAUSED" in cli("alice","ask","bob","denied",ok=False)["error"],"premature intake")
        require(cli("alice","get",rid)["answer"]=="done","reply lost")
        require(not cli("bob","inbox"),"duplicate delivery")
        require(all(f.read_bytes()==b for f,b in saved.items()),"config/key changed")
        ctl("resume")
        require(cli("alice",*ask)["id"]==rid,"different retry id")
        print("PASS restart + paused intake + saved state + retry",v,old,pid)
        return pid
    def interrupt(point,v):
        p=sp.Popen([injector,"agent-update",*args,v],env=dict(os.environ,UNPM_PAUSE_AT=point),
                   stdout=sp.PIPE,bufsize=0)
        try:
            with selectors.DefaultSelector() as sel:
                sel.register(p.stdout,selectors.EVENT_READ)
                while True:
                    require(sel.select(40),"timeout "+point)
                    line=p.stdout.readline()
                    require(line,"missing pause "+point)
                    if line.strip()==("PAUSED "+point).encode():
                        break
            if point=="gated":
                system("kill","--kill-whom=main","--signal=TERM")
            time.sleep(1.1)
            require(field("MainPID")=="0" and not (state/"ual.sock").exists(),"auto-restart during stop")
            guard=sp.run([manager,"agent-exec",root,"alice"],cwd=state,timeout=5)
            require(guard.returncode==75,"startup gate")
            ctl("start",fail="another supervisor")
        finally:
            if p.poll() is None:
                p.kill()
            p.wait(timeout=10)
        require(p.returncode==-9,"not interrupted")
        ctl("start",fail="recovery required")
        ctl("recover")
        print("PASS interrupted update",point)
    require(field("LoadState")=="not-found","unit collision")
    for v in [A,B]:
        source=packages/f"un-agent-link-{v}-linux-x86_64.tar.gz"
        if "--repack" in sys.argv:
            repack(base,manager,root,source,v)
        else:
            sp.run([manager,"stage",root,v,source,pins[v]],check=True)
    sp.run([manager,"activate",root,A],check=True)
    users=["alice","bob"]
    keys={}
    for actor in users+["ops"]:
        (state/actor).write_text(json.dumps(dict(actor=actor,sessions=users if actor!="ops" else ["ops"],ipc=True)))
        key=cli(actor,"session-keygen")
        if actor=="ops":
            (state/"operators.json").write_text(json.dumps(key))
        else:
            keys.update(key)
    (state/"authorized.json").write_text(json.dumps(keys))
    saved={f:f.read_bytes() for f in state.iterdir() if f.is_file()}
    installed = "--file" in sys.argv
    if installed:
        require(sp.check_output([manager,"agent-unit-name",*args],text=True).strip()==unit,"unit name")
        fragment=base/unit
        text=sp.check_output([manager,"agent-unit",*args])
        fragment.write_bytes(text)
        sp.run(["systemd-analyze","--user","verify",fragment],check=True)
    linked=False
    try:
        if installed:
            sp.run(["systemctl","--user","link","--runtime",fragment],check=True)
            linked=True
            require(field("Transient")=="no" and Path(field("FragmentPath")).resolve()==fragment,"unit not loaded")
            print("PASS persistent unit loaded from file")
            fragment.write_bytes(text+b"\n# foreign edit\n")
            ctl("start",fail="unit definition changed")
            require(field("MainPID")=="0","changed unit started")
            fragment.write_bytes(text)
            sp.run(["systemctl","--user","daemon-reload"],check=True)
            print("PASS changed unit rejected")
        if "--gui" in sys.argv:
            from gui_smoke import exercise_gui
            exercise_gui(manager,args,system,field,cli,ready,saved,A,B)
            return
        ctl("start")
        first=ready("0")
        require(field("Restart")=="always","restart policy")
        system("kill","--kill-whom=main","--signal=TERM")
        pid=ready(first)
        require(int(field("NRestarts"))>0,"no auto restart")
        print("PASS Restart=always",first,pid)
        # An unrelated operator config must not bind to this managed unit.
        other=sp.run([manager,"agent-update",*args[:-1],"bob",B],capture_output=True,timeout=20)
        require(other.returncode and field("MainPID")==pid and cli("ops","operator","status")["mode"]=="open","wrong target accepted")
        print("PASS wrong service binding rejected")
        busy=sp.run([manager,"activate",root,B],capture_output=True,timeout=10)
        require(busy.returncode and b"busy" in busy.stderr,"inherited lock")
        ask=("ask","--retry-key","repeat","bob","hello")
        rid=cli("alice",*ask)["id"]
        ctl("update",B,fail="pending or uncertain")
        require(field("MainPID")==pid,"pending work restarted")
        print("PASS live exclusion + pending refusal")
        cli("bob","ack",rid)
        cli("bob","reply",rid,"done")
        require(cli("alice","get",rid)["answer"]=="done","no answer")
        ctl("update",B)
        pid=accept(B,pid)
        if injector:
            for point,winner in [("gated",B),("stopped",B),("before",B),("committed",A)]:
                interrupt(point,A)
                pid=accept(winner,pid)
        else:
            ctl("update",A)
            pid=accept(A,pid)
        ctl("stop")
        time.sleep(.75)
        require(field("MainPID")=="0" and not (state/"ual.sock").exists(),"not stopped")
        print("PASS intentional stop")
        ctl("start")
        require(cli("ops","operator","status")["mode"]=="draining","manual start lost freeze")
        ctl("resume")
        ctl("stop")
        print("PASS manual restart")
    finally:
        if field("LoadState")!="not-found":
            system("stop")
        require(field("MainPID")=="0","live test child")
        if linked:
            link=Path(os.environ["XDG_RUNTIME_DIR"])/"systemd/user"/unit
            require(link.is_symlink() and link.resolve()==fragment,"foreign unit link")
            link.unlink()
            sp.run(["systemctl","--user","daemon-reload"],check=True)
            require(field("LoadState")=="not-found","unit leak")
            print("PASS runtime link removed")


if __name__=="__main__":
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="ual-sd-",dir="/tmp") as tmp:
        exercise(Path(tmp),Path(sys.argv[1]).resolve(),Path(sys.argv[2]).resolve(),
                     Path(sys.argv[3]).resolve() if len(sys.argv)>3 and not sys.argv[3].startswith("--") else None)
