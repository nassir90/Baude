"""A stand-in for `kubectl` and `helm`: made-up clusters for the Kubernetes page and for Databases. It never runs or asks the real one, and
its kubeconfig (`kubeconfig` in the rig, written by rig.py from `config` here) names servers that aren't anywhere.

Contexts: harbour (the current one: two nodes, metrics, some 260 pods), cliff (another machine's: one node, no metrics), fogbound (its
server refuses), and slice-10, slice-2 and Prod with next to nothing in them. A pod deleted stays so, and what controls it makes another.
"""
import json, os, pathlib, sys, time

ARGS = sys.argv[1:]
ROOT = pathlib.Path(ARGS.pop(ARGS.index("--at") + 1))
ARGS.remove("--at")
AT = ROOT / "kube.json"
WORDS = "tide lamp rope chart signal ferry anchor mooring bell ledger".split()
SERVERS = {"harbour": "https://127.0.0.1:1", "cliff": "https://cliff.invalid:6443", "fogbound": "https://127.0.0.1:2", "slice-10": "https://slice-10.invalid", "slice-2": "https://slice-2.invalid", "Prod": "https://prod.invalid"}
BEGAN = 1_700_000_000


def config():
    return json.dumps({"apiVersion": "v1", "kind": "Config", "current-context": "harbour", "clusters": [{"name": n, "cluster": {"server": s}} for n, s in SERVERS.items()],
                       "contexts": [{"name": n, "context": {"cluster": n, "user": "nobody"}} for n in SERVERS], "users": [{"name": "nobody", "user": {}}]}, indent=1)


if ARGS == ["config-for-the-rig"]:
    print(config())
    sys.exit()


def fail(said, code=1):
    print(said, file=sys.stderr)
    sys.exit(code)


def took(flag, default=""):
    """A flag with its value, taken from the arguments: `-n x`, `--n=x`."""
    for i, a in enumerate(ARGS):
        if a == flag and i + 1 < len(ARGS):
            v = ARGS[i + 1]
            del ARGS[i:i + 2]
            return v
        if a.startswith(flag + "="):
            del ARGS[i]
            return a[len(flag) + 1:]
    return default


def has(flag):
    if flag in ARGS:
        ARGS.remove(flag)
        return True
    return False


def kept():
    return json.loads(AT.read_text()) if AT.exists() else {"gone": [], "began": time.time()}


def at(age):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(D["began"] - age))


def tail(text, n=5):
    """The letters a controller puts after a name, always the same for it."""
    x = 11
    for c in text.encode():
        x = (x * 131 + c) % 2147483647
    out = ""
    for _ in range(n):
        out += "bcdfghjklmnpqrstvwxz2456789"[x % 27]
        x = x // 27 + 7919
    return out


# ---- the objects

def meta(kind, name, ns="", age=800000, owner=None, **more):
    m = {"name": name, "uid": f"{kind}-{ns}-{name}".lower(), "resourceVersion": str(1000 + sum((ns + name).encode())), "creationTimestamp": at(age), "labels": {"app": name.split("-")[0]}, **more}
    if ns:
        m["namespace"] = ns
    if owner:
        m["ownerReferences"] = [{"apiVersion": "apps/v1", "kind": owner[0], "name": owner[1], "uid": f"{owner[0]}-{ns}-{owner[1]}".lower(), "controller": True}]
    return m


def asks(cpu, memory, most=True):
    r = {"requests": {"cpu": cpu, "memory": memory}}
    return r | {"limits": {"cpu": "1", "memory": memory.replace("Mi", "0Mi") if memory == "64Mi" else memory}} if most else r


def pod(name, ns, owner, node="pier-1", age=11000, containers=("web",), init=(), look="running", restarts=0, cpu="250m", memory="256Mi"):
    state = {"running": {"running": {"startedAt": at(age)}}, "crash": {"waiting": {"reason": "CrashLoopBackOff", "message": "back-off 5m0s restarting failed container"}}, "pull": {"waiting": {"reason": "ImagePullBackOff"}},
             "creating": {"waiting": {"reason": "ContainerCreating"}}, "done": {"terminated": {"exitCode": 0, "reason": "Completed", "finishedAt": at(age - 60)}}, "failed": {"terminated": {"exitCode": 1, "reason": "Error", "finishedAt": at(age - 60)}}}[look]
    ready = look == "running"
    was = {"terminated": {"exitCode": 137, "reason": "OOMKilled", "finishedAt": at(900)}} if restarts else {}
    one = lambda n, i: {"name": n, "image": f"tidewater/{n}:2.4.1", "imageID": "", "ready": ready or bool(i), "started": ready, "restartCount": restarts if not i else 0, "state": state if not i else {"running": {"startedAt": at(age)}}, "lastState": was if not i else {}}
    return {"apiVersion": "v1", "kind": "Pod", "metadata": meta("Pod", name, ns, age, owner),
            "spec": {"nodeName": node, "serviceAccountName": "default", "restartPolicy": "Always" if owner and owner[0] != "Job" else "Never",
                     "initContainers": [{"name": n, "image": f"tidewater/{n}:1", "resources": {}} for n in init],
                     "containers": [{"name": n, "image": "postgres:15.4" if n == "postgres" else f"tidewater/{n}:2.4.1", "ports": [{"containerPort": 8080}], "resources": asks(cpu, memory) if i == 0 else asks("50m", "64Mi", False),
                                     "envFrom": [{"configMapRef": {"name": "harbour-settings"}}, {"secretRef": {"name": "harbour-keys"}}] if ns == "harbour" else []} for i, n in enumerate(containers)]},
            "status": {"phase": {"done": "Succeeded", "failed": "Failed", "creating": "Pending", "pull": "Pending"}.get(look, "Running"), "podIP": "10.42.0.17", "qosClass": "Burstable",
                       "conditions": [{"type": "Ready", "status": "True" if ready else "False"}],
                       "initContainerStatuses": [{"name": n, "ready": True, "restartCount": 0, "state": {"terminated": {"exitCode": 0, "reason": "Completed", "finishedAt": at(age)}}, "lastState": {}} for n in init],
                       "containerStatuses": [one(n, i) for i, n in enumerate(containers)]}}


def of_controller(kind, name, ns, n, **how):
    """A controller's pods; one deleted has another in its place."""
    out = []
    for i in range(n):
        made = 0
        while True:
            x = f"{name}-{i}" if kind == "StatefulSet" else f"{name}-{tail(f'{name} {i} {made}')}"
            gone = [t for g, t in D["gone"] if g == f"{ns}/{x}"]
            if not gone:
                break
            made += 1
            if kind == "StatefulSet":
                break
        p = pod(x, ns, (kind, name), node=f"pier-{1 + i % 2}", **how)
        if made:
            back = max(t for g, t in D["gone"] if g.startswith(f"{ns}/{name}-"))
            p["metadata"]["creationTimestamp"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(back))
        out.append(p)
    return out


def harbour():
    o = {}
    add = lambda resource, *xs: o.setdefault(resource, []).extend(xs)
    deployments = [("web", "harbour", 3, {"containers": ("web", "proxy"), "init": ("migrate",)}), ("api", "harbour", 2, {"containers": ("api",), "restarts": 4}), ("ferry", "harbour", 1, {"look": "crash", "restarts": 17}),
                   ("lantern", "lantern", 2, {"cpu": "100m", "memory": "64Mi"}), ("oil", "lantern", 1, {"look": "pull"}), ("coredns", "kube-system", 2, {"containers": ("coredns",), "cpu": "100m", "memory": "64Mi", "age": 900000})]
    for name, ns, n, how in deployments:
        rs = f"{name}-{tail(name + ns, 9)}"
        good = how.get("look", "running") == "running"
        add("deployments", {"apiVersion": "apps/v1", "kind": "Deployment", "metadata": meta("Deployment", name, ns), "spec": {"replicas": n, "selector": {"matchLabels": {"app": name}}}, "status": {"replicas": n, "readyReplicas": n if good else 0, "availableReplicas": n if good else 0, "updatedReplicas": n,
             "conditions": [{"type": "Available", "status": "True" if good else "False"}, {"type": "Progressing", "status": "True"}]}})
        add("replicasets", {"apiVersion": "apps/v1", "kind": "ReplicaSet", "metadata": meta("ReplicaSet", rs, ns, owner=("Deployment", name)), "spec": {"replicas": n}, "status": {"replicas": n, "readyReplicas": n if good else 0}})
        add("pods", *of_controller("ReplicaSet", rs, ns, n, **how))
    add("statefulsets", {"apiVersion": "apps/v1", "kind": "StatefulSet", "metadata": meta("StatefulSet", "postgres", "harbour"), "spec": {"replicas": 1, "serviceName": "postgres"}, "status": {"replicas": 1, "readyReplicas": 1}})
    add("pods", *of_controller("StatefulSet", "postgres", "harbour", 1, containers=("postgres",), age=800000, memory="1Gi"))
    add("daemonsets", {"apiVersion": "apps/v1", "kind": "DaemonSet", "metadata": meta("DaemonSet", "log-keeper", "kube-system"), "spec": {}, "status": {"desiredNumberScheduled": 2, "currentNumberScheduled": 2, "numberReady": 2, "updatedNumberScheduled": 2, "numberAvailable": 2}})
    add("pods", *of_controller("DaemonSet", "log-keeper", "kube-system", 2, containers=("keeper",), age=800000, cpu="50m", memory="64Mi"))
    add("cronjobs", {"apiVersion": "batch/v1", "kind": "CronJob", "metadata": meta("CronJob", "night", "night-jobs"), "spec": {"schedule": "0 2 * * *", "suspend": False}, "status": {"lastScheduleTime": at(40000)}})
    for i in range(1, 241):
        job, age = f"night-{29000000 + i * 1440}", 40000 + (240 - i) * 3600
        bad = i % 13 == 0
        if i > 200:
            add("jobs", {"apiVersion": "batch/v1", "kind": "Job", "metadata": meta("Job", job, "night-jobs", age, ("CronJob", "night")), "spec": {"completions": 1}, "status": {"succeeded": 0 if bad else 1, "startTime": at(age), "completionTime": at(age - 60), "conditions": [{"type": "Failed" if bad else "Complete", "status": "True"}]}})
        p = pod(f"{job}-{tail(job)}", "night-jobs", ("Job", job), f"pier-{1 + i % 2}", age, ("night",), look="failed" if bad else "done", cpu="10m", memory="16Mi")
        if f"night-jobs/{p['metadata']['name']}" not in [g for g, _ in D["gone"]]:
            add("pods", p)
    if "harbour/tide-pool" not in [g for g, _ in D["gone"]]:
        add("pods", pod("tide-pool", "harbour", None, age=4000, containers=("pool",)))
    for i in (1, 2):
        add("nodes", {"apiVersion": "v1", "kind": "Node", "metadata": meta("Node", f"pier-{i}", labels={"node-role.kubernetes.io/control-plane": "true"} if i == 1 else {}), "spec": {} if i == 1 else {"taints": []},
                      "status": {"allocatable": {"cpu": "4", "memory": "8Gi", "pods": "110"}, "capacity": {"cpu": "4", "memory": "8Gi", "pods": "110"}, "addresses": [{"type": "InternalIP", "address": f"10.0.0.{i}"}], "nodeInfo": {"kubeletVersion": "v1.31.2"}, "conditions": [{"type": "Ready", "status": "True"}]}})
    add("namespaces", *({"apiVersion": "v1", "kind": "Namespace", "metadata": meta("Namespace", n), "status": {"phase": "Active"}} for n in ("default", "harbour", "kube-system", "lantern", "night-jobs")))
    service = lambda n, ns, kind, port: {"apiVersion": "v1", "kind": "Service", "metadata": meta("Service", n, ns), "spec": {"type": kind, "clusterIP": "10.43.0.12", "ports": [{"port": port, "targetPort": port, "protocol": "TCP"}], "selector": {"app": n}}, "status": {"loadBalancer": {}}}
    add("services", service("web", "harbour", "LoadBalancer", 80), service("api", "harbour", "ClusterIP", 9000), service("postgres", "harbour", "ClusterIP", 5432), service("kube-dns", "kube-system", "ClusterIP", 53))
    add("ingresses", {"apiVersion": "networking.k8s.io/v1", "kind": "Ingress", "metadata": meta("Ingress", "web", "harbour"), "spec": {"rules": [{"host": "harbour.example", "http": {"paths": [{"path": "/", "pathType": "Prefix", "backend": {"service": {"name": "web", "port": {"number": 80}}}}]}}]}, "status": {"loadBalancer": {}}})
    add("configmaps", {"apiVersion": "v1", "kind": "ConfigMap", "metadata": meta("ConfigMap", "harbour-settings", "harbour"), "data": {"TZ": "Europe/Dublin", "LAMP": "on"}}, {"apiVersion": "v1", "kind": "ConfigMap", "metadata": meta("ConfigMap", "coredns", "kube-system"), "data": {"Corefile": ".:53 {\n  errors\n}\n"}})
    add("persistentvolumeclaims", {"apiVersion": "v1", "kind": "PersistentVolumeClaim", "metadata": meta("PersistentVolumeClaim", "data-postgres-0", "harbour"), "spec": {"storageClassName": "local", "resources": {"requests": {"storage": "10Gi"}}, "volumeName": "pv-1"}, "status": {"phase": "Bound", "capacity": {"storage": "10Gi"}}})
    add("storageclasses", {"apiVersion": "storage.k8s.io/v1", "kind": "StorageClass", "metadata": meta("StorageClass", "local"), "provisioner": "example.com/local", "reclaimPolicy": "Delete"})
    crash = next(p for p in o["pods"] if "ferry" in p["metadata"]["name"])
    event = lambda i, kind, reason, said, age, about: {"apiVersion": "v1", "kind": "Event", "metadata": meta("Event", f"{about['metadata']['name']}.{i}", "harbour", age), "type": kind, "reason": reason, "message": said, "count": i, "firstTimestamp": at(age + 5000), "lastTimestamp": at(age),
                                                       "involvedObject": {"kind": about["kind"], "name": about["metadata"]["name"], "namespace": "harbour"}, "source": {"component": "kubelet"}}
    add("events", event(3, "Normal", "Pulled", "Container image already present on machine", 400, crash), event(170, "Warning", "BackOff", "Back-off restarting failed container ferry", 20, crash), event(1, "Normal", "Scheduled", "Successfully assigned harbour/tide-pool to pier-1", 4000, crash))
    add("customresourcedefinitions", {"apiVersion": "apiextensions.k8s.io/v1", "kind": "CustomResourceDefinition", "metadata": meta("CustomResourceDefinition", "buoys.tidewater.example"), "spec": {"group": "tidewater.example", "scope": "Namespaced", "names": {"kind": "Buoy", "plural": "buoys", "singular": "buoy"},
        "versions": [{"name": "v1", "served": True, "storage": True, "additionalPrinterColumns": [{"name": "Colour", "type": "string", "jsonPath": ".spec.colour"}, {"name": "Depth", "type": "integer", "jsonPath": ".spec.depth"}, {"name": "Age", "type": "date", "jsonPath": ".metadata.creationTimestamp"}]}]}})
    add("buoys.tidewater.example", *({"apiVersion": "tidewater.example/v1", "kind": "Buoy", "metadata": meta("Buoy", n, "harbour"), "spec": {"colour": c, "depth": d}} for n, c, d in (("fairway", "red", 12), ("shoal", "green", 3))))
    return o


def small(context):
    names = {"cliff": ("cliff-top",)}.get(context, ())
    pods = [p for n in names for p in of_controller("ReplicaSet", f"{n}-{tail(n, 9)}", "default", 2, containers=("web",))]
    return {"pods": pods, "namespaces": [{"apiVersion": "v1", "kind": "Namespace", "metadata": meta("Namespace", "default"), "status": {"phase": "Active"}}],
            "nodes": [{"apiVersion": "v1", "kind": "Node", "metadata": meta("Node", "ledge"), "status": {"allocatable": {"cpu": "2", "memory": "4Gi"}, "conditions": [{"type": "Ready", "status": "True"}]}}]}


def yaml(x, into=0):
    pad = "  " * into
    if isinstance(x, dict) and x:
        out = []
        for k, v in x.items():
            out.append(f"{pad}{k}: {word(v)}" if not isinstance(v, (dict, list)) or not v else f"{pad}{k}:\n{yaml(v, into + (0 if isinstance(v, list) else 1))}")
        return "\n".join(out)
    if isinstance(x, list) and x:
        return "\n".join(pad + "- " + (word(v) if not isinstance(v, (dict, list)) or not v else yaml(v, into + 1).lstrip()) for v in x)
    return pad + word(x)


def word(v):
    if v is True or v is False:
        return str(v).lower()
    if v is None:
        return "null"
    if v == {} or v == []:
        return "{}" if v == {} else "[]"
    if isinstance(v, str) and (not v or v[0] in "0123456789{[*&!%@`'\"" or ": " in v or "\n" in v or v in ("true", "false")):
        return json.dumps(v)
    return str(v)


def used(name, k, most):
    """What something uses, going up and down slowly."""
    import math
    t = time.time() / 60 + sum(name.encode())
    return most * (0.45 + 0.35 * math.sin(t / 3 + k) + 0.1 * math.sin(t * 2.1))


def metrics(what):
    if context != "harbour":
        fail("Error from server (NotFound): the server could not find the requested resource")
    live = [p for p in O["pods"] if p["status"]["phase"] == "Running"]
    if what == "nodes":
        return {"items": [{"metadata": {"name": f"pier-{i}"}, "usage": {"cpu": f"{used(f'pier{i}', 1, 2400):.0f}m", "memory": f"{used(f'pier{i}', 2, 5000):.0f}Mi"}} for i in (1, 2)]}
    return {"items": [{"metadata": {"name": p["metadata"]["name"], "namespace": p["metadata"]["namespace"]}, "containers": [{"name": c["name"], "usage": {"cpu": f"{used(p['metadata']['name'], 1, 260):.0f}m", "memory": f"{used(p['metadata']['name'], 2, 230):.0f}Mi"}} for c in p["spec"]["containers"]]} for p in live]}


def log(p, container, follow, previous, n):
    """web's proxy writes 200 lines a second while it's followed, the others one."""
    name = p["metadata"]["name"]
    state = next((c for c in p["status"]["containerStatuses"] if c["name"] == container), None)
    if previous and not (state and state["restartCount"]):
        fail(f'Error from server (BadRequest): previous terminated container "{container}" in pod "{name}" not found')
    quick = container == "proxy"
    line = lambda i: f"{time.strftime('%H:%M:%S', time.gmtime(1_760_000_000 + i))} {'WARN' if i % 11 == 0 else 'INFO'}  {container}{' (before)' if previous else ''}: {WORDS[i % 10]} {i} came in from the {WORDS[(i * 7) % 10]}"
    i = 90
    print("\n".join(line(k) for k in range(max(0, i - n), i)), flush=True)
    if state is None or not state["ready"]:
        return
    while follow:
        for _ in range(20 if quick else 1):
            print(line(i))
            i += 1
        sys.stdout.flush()
        time.sleep(0.1 if quick else 1)


# ---- asked

if ARGS[:1] == ["helm"]:
    context = took("--kube-context")
    print(json.dumps([{"name": "harbour", "namespace": "harbour", "revision": "7", "updated": "2026-12-01 09:14:02.1 +0000 UTC", "status": "deployed", "chart": "harbour-2.4.1", "app_version": "2.4.1"},
                      {"name": "lantern", "namespace": "lantern", "revision": "2", "updated": "2026-11-02 19:14:02.1 +0000 UTC", "status": "failed", "chart": "lantern-0.3.0", "app_version": "0.3"}] if context == "harbour" else []))
    sys.exit()
context, server = took("--context", "harbour"), took("--server")
if context not in SERVERS:
    fail(f'error: context "{context}" does not exist')
if context == "fogbound":
    fail("The connection to the server 127.0.0.1:2 was refused - did you specify the right host or port?")
D = kept()
O = harbour() if context == "harbour" else small(context)
verb = ARGS.pop(0) if ARGS else ""
group = {"deployments": "apps", "replicasets": "apps", "statefulsets": "apps", "daemonsets": "apps", "jobs": "batch", "cronjobs": "batch", "ingresses": "networking.k8s.io", "ingressclasses": "networking.k8s.io", "networkpolicies": "networking.k8s.io", "storageclasses": "storage.k8s.io",
         "customresourcedefinitions": "apiextensions.k8s.io", "roles": "rbac.authorization.k8s.io", "rolebindings": "rbac.authorization.k8s.io", "clusterroles": "rbac.authorization.k8s.io", "clusterrolebindings": "rbac.authorization.k8s.io", "horizontalpodautoscalers": "autoscaling",
         "poddisruptionbudgets": "policy", "leases": "coordination.k8s.io", "endpointslices": "discovery.k8s.io", "priorityclasses": "scheduling.k8s.io"}
if verb == "api-resources":
    print("\n".join([n + "." + g for n, g in group.items()] + "pods nodes namespaces services endpoints events configmaps secrets persistentvolumeclaims persistentvolumes serviceaccounts resourcequotas limitranges buoys.tidewater.example".split()))
elif verb == "get":
    took("--request-timeout")
    raw, form, ns, every = took("--raw"), took("-o"), took("-n"), has("--all-namespaces")
    watch, _, _, live = has("--watch"), has("--output-watch-events"), has("--no-headers"), took("--field-selector")
    if raw:
        print(json.dumps(metrics(raw.split("/")[-1])))
        sys.exit()
    what, name = ARGS[0].split("/")[0], ARGS[1] if len(ARGS) > 1 else ""
    what = what if what in O or what.count(".") < 1 else what.split(".")[0] if what.split(".")[0] in group else what
    what = {"deployment": "deployments", "replicaset": "replicasets", "job": "jobs", "pod": "pods"}.get(what, what)
    every_one = lambda: [x for x in O.get(what, []) if not ns or x["metadata"].get("namespace") == ns]
    if what == "secrets":
        print(f"harbour\tharbour-keys\tOpaque\t{at(800000)}\tDATABASE_URL,TOKEN,\nlantern\toil\tkubernetes.io/tls\t{at(90000)}\ttls.crt,tls.key,")
    elif name:
        x = next((x for x in every_one() if x["metadata"]["name"] == name), None) or fail(f'Error from server (NotFound): {what} "{name}" not found')
        print(yaml(x) if form == "yaml" else json.dumps(x))
    elif form == "name":
        print("\n".join(f"{what.rstrip('s')}/{x['metadata']['name']}" for x in every_one()))
    elif form.startswith("custom-columns"):
        print("\n".join(f"{x['metadata']['name']}  {x['status']['allocatable']['cpu']}  {x['status']['allocatable']['memory']}" for x in every_one()))
    elif form.startswith("jsonpath"):
        for p in every_one():
            if p["status"]["phase"] in ("Succeeded", "Failed"):
                continue
            print(f"pod\t{p['metadata']['namespace']}\t{p['metadata']['name']}\t{p['spec']['nodeName']}\t")
            for c in p["spec"]["containers"]:
                print(f"container\t\t{json.dumps(c['resources'])}")
    elif watch:
        shown = {}
        while True:
            now = {x["metadata"]["uid"]: x for x in every_one()}
            for u, x in now.items():
                if json.dumps(shown.get(u)) != json.dumps(x):
                    print(json.dumps({"type": "MODIFIED" if u in shown else "ADDED", "object": x}))
            for u in shown.keys() - now.keys():
                print(json.dumps({"type": "DELETED", "object": shown[u]}))
            shown = now
            sys.stdout.flush()
            seen = AT.stat().st_mtime_ns if AT.exists() else 0
            while (AT.stat().st_mtime_ns if AT.exists() else 0) == seen:
                time.sleep(0.2)
                if os.getppid() == 1:
                    sys.exit()
            D = kept()
            O = harbour() if context == "harbour" else small(context)
    else:
        print(json.dumps({"apiVersion": "v1", "kind": "List", "items": every_one()}))
elif verb == "delete":
    ns, name = took("-n"), ARGS[1]
    if not any(p["metadata"]["name"] == name and p["metadata"]["namespace"] == ns for p in O["pods"]):
        fail(f'Error from server (NotFound): pods "{name}" not found')
    time.sleep(0.4)
    D["gone"].append([f"{ns}/{name}", time.time()])
    new = AT.with_suffix(".new")
    new.write_text(json.dumps(D))
    new.replace(AT)
    print(f'pod "{name}" {"force " if "--force" in ARGS else ""}deleted')
elif verb == "logs":
    ns, container, n, follow, previous = took("-n"), took("-c"), int(took("--tail", "1000")), has("-f"), has("--previous")
    p = next((p for p in O["pods"] if p["metadata"]["name"] == ARGS[0] and p["metadata"]["namespace"] == ns), None) or fail(f'Error from server (NotFound): pods "{ARGS[0]}" not found')
    log(p, container, follow, previous, n)
elif verb == "exec":
    run = ARGS[ARGS.index("--") + 1:]
    container = ARGS[ARGS.index("-c") + 1] if "-c" in ARGS[:ARGS.index("--")] else "first"
    if run[:2] == ["sh", "-c"] and "-it" in ARGS:
        print(f"(a made-up shell in {container})", flush=True)
        os.environ.pop("ENV", None)
        os.environ["PS1"] = "/app # "
        os.execv("/bin/sh", ["sh"])
    if run[0] in ("echo", "sleep"):
        os.execvp(run[0], run)
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent)); import fake_db
    fake_db.answered(ARGS[ARGS.index("-n") + 2] if "-n" in ARGS else "", run)
    fail("error: no such program here", 127)
else:
    fail(f"error: unknown command {verb!r} for \"kubectl\"")
