"""Self-check for the parts of scripts/osw that need no sandbox.

Run with `python3 scripts/test_osw.py` (also part of `make check`). The script
has no `.py` suffix, so it is loaded by path; every test here is a pure
function or a local socket.
"""

import importlib.util
import json
import os
import socket
import subprocess
import sys
import time
import unittest
from importlib.machinery import SourceFileLoader
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load(name: str):
    path = HERE / name.replace("_", "-")
    spec = importlib.util.spec_from_loader(name, SourceFileLoader(name, str(path)))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


osw = load("osw")
gateway = load("osw_gateway")

HOLDER = """
import os, socket, sys, time
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen(1)
open(sys.argv[2], "w").write(str(os.getpid()))
time.sleep(30)
"""


class Forwarding(unittest.TestCase):
    def setUp(self):
        self.port = 0
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]

    def test_forward_bind(self):
        self.assertEqual(osw.forward_bind("3000"), ("127.0.0.1", 3000, 3000))
        self.assertEqual(osw.forward_bind("*:3000"), ("127.0.0.1", 3000, 3000))
        self.assertEqual(
            osw.forward_bind("0.0.0.0:3002:127.0.0.1:8000"), ("0.0.0.0", 3002, 8000)
        )

    def test_listener_pids_sees_ipv4_and_ipv6(self):
        """`ss` filters on `sport = :PORT`; a space or a missing : finds nothing."""
        with socket.socket() as s4, socket.socket(socket.AF_INET6) as s6:
            s4.bind(("127.0.0.1", 0))
            s4.listen(1)
            port4 = s4.getsockname()[1]
            s6.bind(("::1", 0))
            s6.listen(1)
            port6 = s6.getsockname()[1]
            self.assertEqual(osw.listener_pids(port4), [os.getpid()])
            self.assertEqual(osw.listener_pids(port6), [os.getpid()])
            with socket.socket() as free:
                free.bind(("127.0.0.1", 0))
                port_free = free.getsockname()[1]
            self.assertEqual(osw.listener_pids(port_free), [])

    def _holder(self, extra_env=None):
        ready = HERE.parent / ".osw-test-ready"
        ready.unlink(missing_ok=True)
        proc = subprocess.Popen(
            [sys.executable, "-c", HOLDER, str(self.port), str(ready)],
            env={**os.environ, **(extra_env or {})},
        )
        self.addCleanup(lambda: (proc.kill(), ready.unlink(missing_ok=True)))
        for _ in range(50):
            if ready.exists() and osw.listener_pids(self.port):
                return proc
            time.sleep(0.1)
        self.fail("the test listener never came up")

    def test_port_owner_reads_the_environment(self):
        self._holder({"OPENSHELL_FORWARD_SANDBOX_ID": "abc-123"})
        self.assertEqual(osw.port_owner(self.port), "abc-123")

    def test_port_owner_ignores_an_unrelated_listener(self):
        self._holder()
        self.assertIsNone(osw.port_owner(self.port))

    def test_start_forwards_knows_the_sandboxs_own_forward(self):
        self._holder({"OPENSHELL_FORWARD_SANDBOX_ID": "abc-123"})
        listing = '{"sandboxes": [{"name": "demo", "id": "abc-123"}]}'
        osw.osw = lambda *a, **kw: subprocess.CompletedProcess(
            [str(x) for x in a], 0, listing, ""
        )
        osw.forward_tunnel = lambda *a, **kw: None
        self.assertEqual(
            osw.start_forwards("demo", [str(self.port)]), {self.port}
        )

    def test_start_forwards_skips_another_sandboxs_forward(self):
        self._holder({"OPENSHELL_FORWARD_SANDBOX_ID": "abc-123"})
        osw.osw = lambda *a, **kw: subprocess.CompletedProcess(
            [str(x) for x in a], 0, '{"sandboxes": [{"name": "other", "id": "zzz"}]}', ""
        )
        osw.forward_tunnel = lambda *a, **kw: None
        self.assertEqual(osw.start_forwards("other", [str(self.port)]), set())


class Branch(unittest.TestCase):
    def test_check_and_shell_accept_the_base_branch_they_are_on(self):
        # Stub the checkout: CI runs a detached HEAD on the PR merge commit, so
        # the real `current_branch` would die before anything is tested.
        manifest = {"base_branch": "main"}
        root = osw.repo_root()
        self.addCleanup(setattr, osw, "current_branch", osw.current_branch)
        for branch in ("main", "feat-x"):
            osw.current_branch = lambda r, b=branch: b
            self.assertEqual(
                osw.resolve_branch(root, manifest, None, allow_base=True), branch
            )


class CheckEnv(unittest.TestCase):
    def test_plain_check_clears_every_sccache_pointer(self):
        env = osw.check_env({"agent": {"env": {}}}, sccache=False)
        self.assertEqual(env["RUSTC_WRAPPER"], "")
        self.assertEqual(env["SCCACHE_REDIS_ENDPOINT"], "")


class GatewayPid(unittest.TestCase):
    def test_a_reused_pid_is_not_a_gateway(self):
        """A pid file naming an unrelated live process must not count."""
        noise = subprocess.Popen(["sleep", "2"])
        self.addCleanup(noise.kill)
        self.addCleanup(noise.wait)
        gateway.DATA = Path(
            os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share"
        ) / "osw-gateway-test"
        try:
            gateway.DATA.mkdir(parents=True, exist_ok=True)
            (gateway.DATA / "gateway.pid").write_text(f"{noise.pid}\n")
            self.assertIsNone(gateway.gateway_pid())
        finally:
            subprocess.run(["rm", "-rf", str(gateway.DATA)])

    def test_the_gateways_own_pid_counts(self):
        proc = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(2)", "openshell-gateway"]
        )
        self.addCleanup(proc.kill)
        self.addCleanup(proc.wait)
        gateway.DATA = Path(
            os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share"
        ) / "osw-gateway-test"
        try:
            gateway.DATA.mkdir(parents=True, exist_ok=True)
            (gateway.DATA / "gateway.pid").write_text(f"{proc.pid}\n")
            self.assertEqual(gateway.gateway_pid(), proc.pid)
        finally:
            subprocess.run(["rm", "-rf", str(gateway.DATA)])


if __name__ == "__main__":
    unittest.main()
