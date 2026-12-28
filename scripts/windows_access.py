"""Check the real store and named pipe DACLs on a disposable Windows CI runner."""

import ctypes
import os
import secrets
import shutil
import subprocess
import sys
from contextlib import contextmanager
from ctypes import byref, wintypes
from pathlib import Path

if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or sys.platform != "win32":
    sys.exit("This test creates a local account. Run it only on a hosted Windows runner.")

kernel = ctypes.WinDLL("kernel32", use_last_error=True)
kernel.CreateFileW.argtypes = [
    wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID,
    wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE,
]
kernel.CreateFileW.restype = wintypes.HANDLE
security = ctypes.WinDLL("advapi32", use_last_error=True)
accounts = ctypes.WinDLL("netapi32")


class UserInfo1(ctypes.Structure):
    _fields_ = [
        ("name", wintypes.LPWSTR),
        ("password", wintypes.LPWSTR),
        ("password_age", wintypes.DWORD),
        ("privilege", wintypes.DWORD),
        ("home", wintypes.LPWSTR),
        ("comment", wintypes.LPWSTR),
        ("flags", wintypes.DWORD),
        ("script", wintypes.LPWSTR),
    ]


@contextmanager
def second_user():
    # Keep the random password in memory only. USER_PRIV_USER and UF_SCRIPT.
    name = "plm-" + secrets.token_hex(6)
    user = UserInfo1(name, secrets.token_urlsafe(24) + "!9aA", 0, 1, None, None, 1, None)
    status = accounts.NetUserAdd(None, 1, byref(user), None)
    if status:
        raise ctypes.WinError(status)
    token = wintypes.HANDLE()
    try:
        # LOGON32_LOGON_INTERACTIVE, local machine only.
        if not security.LogonUserW(name, ".", user.password, 2, 0, byref(token)):
            raise ctypes.WinError(ctypes.get_last_error())
        if not security.ImpersonateLoggedOnUser(token):
            raise ctypes.WinError(ctypes.get_last_error())
        try:
            yield
        finally:
            if not security.RevertToSelf():
                raise ctypes.WinError(ctypes.get_last_error())
    finally:
        if token:
            kernel.CloseHandle(token)
        status = accounts.NetUserDel(None, name)
        if status:
            raise ctypes.WinError(status)


GENERIC_READ = 0x80000000
GENERIC_WRITE = 0x40000000
OPEN_EXISTING = 3
# Match the client's FILE_FLAG_OVERLAPPED, SECURITY_SQOS_PRESENT and SECURITY_IDENTIFICATION.
PIPE_FLAGS = 0x40000000 | 0x100000 | 0x10000


def expect_denied(path, access=GENERIC_READ, *, pipe=False):
    share = 0 if pipe else 7  # Allow all file sharing for database reads.
    flags = PIPE_FLAGS if pipe else 0
    handle = kernel.CreateFileW(str(path), access, share, None, OPEN_EXISTING, flags, None)
    if handle != wintypes.HANDLE(-1).value:
        kernel.CloseHandle(wintypes.HANDLE(handle))
        sys.exit(f"Another user could open {path}")
    if ctypes.get_last_error() != 5:  # ERROR_ACCESS_DENIED
        raise ctypes.WinError(ctypes.get_last_error())
    print(f"Access denied for {path}")


def pipes():
    return {name for name in os.listdir("\\\\.\\pipe\\") if name.startswith("palimpsest-")}


def check(store):
    before = pipes()
    cli = ["target/debug/palimpsest.exe", "--store", store]
    with subprocess.Popen([*cli, "serve"], stdout=subprocess.PIPE) as owner:
        try:
            if owner.stdout.readline().strip() != b"ready":
                sys.exit("Owner failed to start")
            pipe, = pipes() - before
            subprocess.run([*cli, "resolve", "fixture"], check=True)
            with second_user():
                # Ensure access is denied by the store, not an inaccessible parent.
                if store.name not in os.listdir(store.parent):
                    sys.exit("Store missing from shared parent")
                try:
                    os.listdir(store)
                except PermissionError as error:
                    if error.winerror != 5:
                        raise
                else:
                    sys.exit("Another user could list the store")
                expect_denied(store / "memory.db")
                expect_denied(store / "owner.lock")
                for access in (GENERIC_READ, GENERIC_WRITE, GENERIC_READ | GENERIC_WRITE):
                    expect_denied("\\\\.\\pipe\\" + pipe, access, pipe=True)
            subprocess.run([*cli, "resolve", "fixture"], check=True)
        finally:
            owner.kill()


parent = Path(os.environ["PUBLIC"]) / ("palimpsest-" + secrets.token_hex(8))
parent.mkdir()
try:
    check(parent / "private store")
finally:
    shutil.rmtree(parent)
