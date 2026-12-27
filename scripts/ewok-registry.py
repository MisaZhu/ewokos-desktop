#!/usr/bin/env python3
"""ewok-registry.py — Standard npm-compatible HTTP Registry server for EwokOS.

Serves local package directories and/or pre-packed `.tgz` tarballs from
`~/Documents/ewokos-apps` (default) over the standard npm Registry HTTP API:
  - GET  /-/ping
  - GET  /-/v1/search?text=<q>&size=<n>
  - GET  /-/v1/entity/<entityId>      (fast entityId -> package resolver)
  - GET  /<pkg>                       (standard npm packument; supports @scope/name & @scope%2Fname)
  - GET  /<pkg>/-/<filename>.tgz      (standard POSIX ustar gzipped tarball with `package/` prefix)
  - PUT  /<pkg>                       (optional publish into the repository directory)

Zero external dependencies (Python 3 stdlib only). Works with both `/bin/ewok`
inside EwokOS QEMU (`http://10.0.2.2:4873`) and standard `npm` clients on macOS.
"""

from __future__ import annotations

import argparse
import base64
import gzip
import hashlib
import io
import json
import os
import re
import shutil
import signal
import sys
import tarfile
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

SKIP_NAMES = {".git", ".DS_Store", "node_modules", "__pycache__"}


def _dir_fingerprint(pkg_dir: Path) -> tuple[float, int]:
    """Fast mtime + file count fingerprint for hot-reloading packages on disk."""
    latest = 0.0
    count = 0
    for root, dirs, files in os.walk(pkg_dir):
        dirs[:] = [d for d in dirs if d not in SKIP_NAMES and not d.startswith(".")]
        for fname in files:
            if fname in SKIP_NAMES or fname.startswith("."):
                continue
            p = Path(root) / fname
            try:
                st = p.stat()
                if st.st_mtime > latest:
                    latest = st.st_mtime
                count += 1
            except OSError:
                pass
    return (latest, count)


def _pack_directory_to_tgz(pkg_dir: Path) -> tuple[bytes, int]:
    """Pack a package folder into a deterministic standard npm POSIX ustar .tgz
    with `package/` root prefix. Returns (tgz_bytes, unpacked_size)."""
    raw_tar = io.BytesIO()
    unpacked_size = 0
    files_to_pack: list[tuple[str, Path]] = []

    for root, dirs, files in os.walk(pkg_dir):
        dirs[:] = sorted(d for d in dirs if d not in SKIP_NAMES and not d.startswith("."))
        for fname in sorted(files):
            if fname in SKIP_NAMES or fname.startswith("."):
                continue
            full = Path(root) / fname
            rel = full.relative_to(pkg_dir).as_posix()
            files_to_pack.append((rel, full))

    with tarfile.open(fileobj=raw_tar, mode="w", format=tarfile.USTAR_FORMAT) as tf:
        for rel, full in files_to_pack:
            data = full.read_bytes()
            unpacked_size += len(data)
            info = tarfile.TarInfo(name=f"package/{rel}")
            info.size = len(data)
            info.mtime = int(full.stat().st_mtime)
            info.mode = 0o644
            info.uid = 0
            info.gid = 0
            info.uname = ""
            info.gname = ""
            tf.addfile(info, io.BytesIO(data))

    gz_buf = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=gz_buf, compresslevel=6, mtime=0) as gz:
        gz.write(raw_tar.getvalue())
    return gz_buf.getvalue(), unpacked_size


def _safe_tarball_filename(pkg_name: str, version: str) -> str:
    base = pkg_name.split("/")[-1]
    base = re.sub(r"[^A-Za-z0-9._-]", "-", base)
    ver = re.sub(r"[^A-Za-z0-9._-]", "-", version)
    return f"{base}-{ver}.tgz"


SKIP_SUBDIRS = {"node_modules", "assets", "references", "scripts", "res", "__pycache__"}


def _collect_fractal_entities_dir(pkg_dir: Path, root_manifest: dict[str, Any]) -> list[dict[str, Any]]:
    """Aggregate entities from root `package.json` and nested level-2 fractal sub-entities
    (`*-service/`, `*-widget/`, `*-skill/`) inside a cluster directory."""
    entities: list[dict[str, Any]] = []
    seen_ids: set[str] = set()
    for e in root_manifest.get("entities", []):
        if isinstance(e, dict) and e.get("id"):
            entities.append(e)
            seen_ids.add(str(e["id"]))

    for sub in sorted(pkg_dir.iterdir()):
        if not sub.is_dir() or sub.name.startswith(".") or sub.name in SKIP_SUBDIRS:
            continue
        sub_pj = sub / "package.json"
        if not sub_pj.is_file():
            continue
        try:
            sub_m = json.loads(sub_pj.read_text(encoding="utf-8"))
        except Exception:
            continue
        for e in sub_m.get("entities", []):
            if isinstance(e, dict) and e.get("id") and str(e["id"]) not in seen_ids:
                ent_copy = dict(e)
                if ent_copy.get("entry"):
                    ent_copy["entry"] = f"{sub.name}/{ent_copy['entry']}"
                entities.append(ent_copy)
                seen_ids.add(str(e["id"]))
    return entities


def _collect_fractal_entities_tgz(tf: tarfile.TarFile, root_manifest: dict[str, Any]) -> list[dict[str, Any]]:
    """Aggregate entities from root `package/package.json` and nested `package/*/package.json` inside a `.tgz`."""
    entities: list[dict[str, Any]] = []
    seen_ids: set[str] = set()
    for e in root_manifest.get("entities", []):
        if isinstance(e, dict) and e.get("id"):
            entities.append(e)
            seen_ids.add(str(e["id"]))

    for member in sorted(tf.getmembers(), key=lambda m: m.name):
        if not member.isfile():
            continue
        parts = [p for p in member.name.lstrip("./").split("/") if p]
        if len(parts) == 3 and parts[0] == "package" and parts[2] == "package.json":
            sub_name = parts[1]
            if sub_name.startswith(".") or sub_name in SKIP_SUBDIRS:
                continue
            try:
                f = tf.extractfile(member)
                if not f:
                    continue
                sub_m = json.loads(f.read().decode("utf-8"))
            except Exception:
                continue
            for e in sub_m.get("entities", []):
                if isinstance(e, dict) and e.get("id") and str(e["id"]) not in seen_ids:
                    ent_copy = dict(e)
                    if ent_copy.get("entry"):
                        ent_copy["entry"] = f"{sub_name}/{ent_copy['entry']}"
                    entities.append(ent_copy)
                    seen_ids.add(str(e["id"]))
    return entities


class LocalPackageStore:
    """Scans a local directory (default ~/Documents/ewokos-apps) for unpacked
    fractal package directories and `.tgz` tarballs with mtime-based tarball caching."""

    def __init__(self, repo_dir: Path) -> None:
        self.repo_dir = repo_dir
        self._tgz_cache: dict[str, tuple[tuple[float, int], bytes, int, str, str]] = {}

    def scan(self) -> dict[str, dict[str, Any]]:
        """Return map of pkg_name -> { manifest, version, tgz_bytes, unpacked_size,
        integrity, shasum, filename, source_path }."""
        packages: dict[str, dict[str, Any]] = {}
        if not self.repo_dir.exists():
            return packages

        for entry in sorted(self.repo_dir.iterdir()):
            if entry.name.startswith("."):
                continue

            if entry.is_dir():
                manifest_path = entry / "package.json"
                if not manifest_path.is_file():
                    continue
                try:
                    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
                except Exception:
                    continue
                name = manifest.get("name")
                version = manifest.get("version", "0.0.0")
                if not isinstance(name, str) or not name:
                    continue

                merged_manifest = dict(manifest)
                merged_manifest["entities"] = _collect_fractal_entities_dir(entry, manifest)

                fp = _dir_fingerprint(entry)
                cache_key = str(entry.resolve())
                cached = self._tgz_cache.get(cache_key)
                if cached and cached[0] == fp:
                    _, tgz_bytes, unpacked_size, integrity, shasum = cached
                else:
                    tgz_bytes, unpacked_size = _pack_directory_to_tgz(entry)
                    sha256_b64 = base64.b64encode(hashlib.sha256(tgz_bytes).digest()).decode("ascii")
                    integrity = f"sha256-{sha256_b64}"
                    shasum = hashlib.sha1(tgz_bytes).hexdigest()
                    self._tgz_cache[cache_key] = (fp, tgz_bytes, unpacked_size, integrity, shasum)

                packages[name] = {
                    "name": name,
                    "version": str(version),
                    "manifest": merged_manifest,
                    "tgz_bytes": tgz_bytes,
                    "unpacked_size": unpacked_size,
                    "integrity": integrity,
                    "shasum": shasum,
                    "filename": _safe_tarball_filename(name, str(version)),
                    "source_path": str(entry),
                }

            elif entry.is_file() and entry.name.endswith(".tgz"):
                try:
                    tgz_bytes = entry.read_bytes()
                    with tarfile.open(fileobj=io.BytesIO(tgz_bytes), mode="r:gz") as tf:
                        m = None
                        for cand in ("package/package.json", "package.json", "./package/package.json"):
                            try:
                                f = tf.extractfile(cand)
                                if f:
                                    m = json.loads(f.read().decode("utf-8"))
                                    break
                            except KeyError:
                                continue
                        if not m or not m.get("name"):
                            continue
                        merged_m = dict(m)
                        merged_m["entities"] = _collect_fractal_entities_tgz(tf, m)
                        unpacked_size = sum(ti.size for ti in tf.getmembers() if ti.isfile())
                except Exception:
                    continue
                name = str(m["name"])
                version = str(m.get("version", "0.0.0"))
                sha256_b64 = base64.b64encode(hashlib.sha256(tgz_bytes).digest()).decode("ascii")
                packages[name] = {
                    "name": name,
                    "version": version,
                    "manifest": merged_m,
                    "tgz_bytes": tgz_bytes,
                    "unpacked_size": unpacked_size,
                    "integrity": f"sha256-{sha256_b64}",
                    "shasum": hashlib.sha1(tgz_bytes).hexdigest(),
                    "filename": entry.name,
                    "source_path": str(entry),
                }

        return packages

    def resolve_pkg(self, raw_name: str, pkgs: dict[str, dict[str, Any]]) -> dict[str, Any] | None:
        if raw_name in pkgs:
            return pkgs[raw_name]
        if not raw_name.startswith("@") and f"@ewok/{raw_name}" in pkgs:
            return pkgs[f"@ewok/{raw_name}"]
        lower = raw_name.lower()
        for k, v in pkgs.items():
            if k.lower() == lower or k.split("/")[-1].lower() == lower:
                return v
        # Fallback: match unscoped name without fractal type suffix (e.g. `worldclock` -> `@ewok/worldclock-widget`)
        for suffix in ("-widget", "-service", "-skill"):
            cand = f"{lower}{suffix}"
            for k, v in pkgs.items():
                if k.split("/")[-1].lower() == cand:
                    return v
        # Fallback: match by declared entity shortId or entity id
        for v in pkgs.values():
            for e in v["manifest"].get("entities", []):
                if isinstance(e, dict) and (
                    str(e.get("shortId", "")).lower() == lower
                    or str(e.get("id", "")).lower() == lower
                ):
                    return v
        return None


def make_handler(store: LocalPackageStore):
    class RegistryHandler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt: str, *args: Any) -> None:
            sys.stderr.write(f"[ewok-registry] {self.address_string()} - {fmt % args}\n")

        def _base_url(self) -> str:
            host = self.headers.get("Host") or f"127.0.0.1:{self.server.server_port}"
            return f"http://{host}"

        def _send_json(self, status: int, obj: Any) -> None:
            body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

        def _send_bytes(self, status: int, content_type: str, data: bytes) -> None:
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self) -> None:
            parsed = urllib.parse.urlsplit(self.path)
            path = parsed.path
            qs = urllib.parse.parse_qs(parsed.query)

            if path == "/-/ping" or path == "/":
                pkgs = store.scan()
                self._send_json(200, {
                    "ok": True,
                    "service": "ewok-registry",
                    "protocol": "npm-v1",
                    "repoDir": str(store.repo_dir),
                    "packages": len(pkgs),
                })
                return

            if path == "/-/v1/search":
                text = (qs.get("text") or [""])[0].strip().lower()
                try:
                    size = max(1, min(100, int((qs.get("size") or ["25"])[0])))
                except ValueError:
                    size = 25
                pkgs = store.scan()
                objects = []
                for name, p in pkgs.items():
                    m = p["manifest"]
                    desc = str(m.get("description", ""))
                    entities = m.get("entities", [])
                    haystack = " ".join([
                        name, desc,
                        " ".join(str(k) for k in m.get("keywords", [])),
                        " ".join(f"{e.get('id','')} {e.get('name','')} {e.get('shortId','')}" for e in entities if isinstance(e, dict)),
                    ]).lower()
                    if text and text not in haystack:
                        continue
                    objects.append({
                        "package": {
                            "name": name,
                            "version": p["version"],
                            "description": desc,
                            "keywords": m.get("keywords", []),
                            "entities": [
                                {
                                    "id": e.get("id", ""),
                                    "type": e.get("type", ""),
                                    "name": e.get("name", ""),
                                    "shortId": e.get("shortId", ""),
                                    "icon": e.get("icon", ""),
                                    "accent": e.get("accent", ""),
                                    "standalone": bool(e.get("standalone", False)),
                                }
                                for e in entities if isinstance(e, dict)
                            ],
                        },
                        "score": {"final": 1.0, "detail": {"quality": 1.0, "popularity": 1.0, "maintenance": 1.0}},
                    })
                self._send_json(200, {
                    "objects": objects[:size],
                    "total": len(objects),
                    "time": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                })
                return

            if path.startswith("/-/v1/entity/"):
                eid = urllib.parse.unquote(path[len("/-/v1/entity/"):]).strip()
                pkgs = store.scan()
                for name, p in pkgs.items():
                    for e in p["manifest"].get("entities", []):
                        if isinstance(e, dict) and (
                            e.get("id", "").lower() == eid.lower()
                            or e.get("shortId", "").lower() == eid.lower()
                        ):
                            self._send_json(200, {
                                "entityId": e.get("id", eid),
                                "package": name,
                                "version": p["version"],
                            })
                            return
                self._send_json(404, {"error": f"entity '{eid}' not found"})
                return

            # Tarball download: /<pkg>/-/<filename>.tgz
            if "/-/" in path:
                left, fname = path.split("/-/", 1)
                raw_name = urllib.parse.unquote(left.lstrip("/"))
                pkgs = store.scan()
                p = store.resolve_pkg(raw_name, pkgs)
                if not p:
                    self._send_json(404, {"error": f"package '{raw_name}' not found"})
                    return
                self._send_bytes(200, "application/octet-stream", p["tgz_bytes"])
                return

            # Packument: GET /<pkg> (supports @scope/name and @scope%2Fname)
            raw_name = urllib.parse.unquote(path.lstrip("/"))
            pkgs = store.scan()
            p = store.resolve_pkg(raw_name, pkgs)
            if not p:
                self._send_json(404, {"error": f"package '{raw_name}' not found"})
                return

            m = dict(p["manifest"])
            ver = p["version"]
            enc_name = urllib.parse.quote(p["name"], safe="@/")
            tarball_url = f"{self._base_url()}/{enc_name}/-/{p['filename']}"
            m["dist"] = {
                "tarball": tarball_url,
                "integrity": p["integrity"],
                "shasum": p["shasum"],
                "unpackedSize": p["unpacked_size"],
            }
            packument = {
                "_id": p["name"],
                "name": p["name"],
                "description": m.get("description", ""),
                "dist-tags": {"latest": ver},
                "versions": {ver: m},
                "time": {ver: time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())},
            }
            self._send_json(200, packument)

        def do_PUT(self) -> None:
            """Accept standard npm publish payload (base64 _attachments) and
            save the `.tgz` into ~/Documents/ewokos-apps/."""
            clen = int(self.headers.get("Content-Length") or "0")
            if clen <= 0 or clen > 32 * 1024 * 1024:
                self._send_json(400, {"error": "invalid content length"})
                return
            try:
                payload = json.loads(self.rfile.read(clen).decode("utf-8"))
                attachments = payload.get("_attachments") or {}
                if not attachments:
                    self._send_json(400, {"error": "missing _attachments"})
                    return
                store.repo_dir.mkdir(parents=True, exist_ok=True)
                saved = []
                for fname, att in attachments.items():
                    safe = Path(fname).name
                    if not safe.endswith(".tgz"):
                        safe += ".tgz"
                    raw = base64.b64decode(att["data"])
                    (store.repo_dir / safe).write_bytes(raw)
                    saved.append(safe)
                self._send_json(201, {"ok": True, "published": saved})
            except Exception as exc:
                self._send_json(500, {"error": str(exc)})

    return RegistryHandler


def main() -> int:
    ap = argparse.ArgumentParser(description="EwokOS npm-compatible local registry server")
    ap.add_argument(
        "--dir",
        default=os.environ.get("EWOK_REPO_DIR", str(Path.home() / "Documents" / "ewokos-apps")),
        help="Repository root directory (default: ~/Documents/ewokos-apps)",
    )
    ap.add_argument(
        "--host",
        default=os.environ.get("EWOK_REGISTRY_HOST", "0.0.0.0"),
        help="Bind host (default: 0.0.0.0 so QEMU 10.0.2.2 and Mac 127.0.0.1 both work)",
    )
    ap.add_argument(
        "--port",
        type=int,
        default=int(os.environ.get("EWOK_REGISTRY_PORT", "4873")),
        help="Bind port (default: 4873)",
    )
    args = ap.parse_args()

    repo_dir = Path(args.dir).expanduser()
    repo_dir.mkdir(parents=True, exist_ok=True)
    store = LocalPackageStore(repo_dir)
    pkgs = store.scan()

    httpd = ThreadingHTTPServer((args.host, args.port), make_handler(store))
    httpd.daemon_threads = True

    def _stop(_sig: int, _frame: Any) -> None:
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, _stop)
    sys.stderr.write(
        f"[ewok-registry] listening on http://{args.host}:{args.port} "
        f"(QEMU guest: http://10.0.2.2:{args.port}) | repo={repo_dir} ({len(pkgs)} packages)\n"
    )
    sys.stderr.flush()
    try:
        httpd.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        httpd.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
