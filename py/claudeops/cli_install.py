"""Ayarlar > Model'deki CLI kurulum yordamı -- claude/codex/copilot/agy'yi
claudeops'un kendi bin dizinine kurar.

İki farklı kurulum mekanizması var:
- npm --prefix (claude/codex/copilot): `-g` "global" anlamına gelse de
  `--prefix` verildiğinde npm sistem geneli hiçbir yere dokunmuyor, kurulum
  TAMAMEN `INSTALL_DIR` altında kalıyor (sudo gerekmiyor, makineyi paylaşan
  başka bir kullanıcıyı ETKİLEMİYOR).
- resmi kurulum script'i + `--dir` (agy/Antigravity): `antigravity.google/
  cli/install.sh` kendi SHA512 doğrulaması yapıyor ve bir `--dir <path>`
  bayrağı sunuyor (2026-09-25, kullanıcı buldu, script indirilip incelendi --
  claude.ai/install.sh'nin aksine bu GERÇEKTEN özel bir dizin kabul ediyor).

İkisi de native/curl installer'ların "hep ~/.local/bin'e kurar, hedef dizin
seçilemiyor" kısıtından BAĞIMSIZ, claudeops'un kendi dizinine yönlendirilebiliyor.

npm/Node.js kendisi de yoksa (2026-09-25, ulak_31'de canlı yaşandı --
`provision-user.sh`/`bootstrap-remote-host.sh` Node.js'i hiç kurmuyor) resmi
nvm script'iyle (https://github.com/nvm-sh/nvm) TAMAMEN kullanıcı-yerel
(~/.nvm, sudo/sistem geneli hiçbir şey değişmez) bootstrap edilir, npm
paketlerinin kendisiyle AYNI "sadece bu kullanıcı" ilkesi.

Leaf modül (sadece paths/settings'e bağımlı, settings.py'yle aynı disiplin).
"""
from __future__ import annotations
import fcntl
import json
import os
import shlex
import shutil
import subprocess
import tempfile
from typing import Any, Dict, List, Optional

from .childgroup import _run_grouped
from .paths import CLAUDEOPS_DIR
from .settings import load_settings, save_settings

INSTALL_DIR = os.path.join(CLAUDEOPS_DIR, "bin")
NVM_DIR = os.path.join(os.path.expanduser("~"), ".nvm")
NVM_SH = os.path.join(NVM_DIR, "nvm.sh")
# 2026-09-25'te doğrulandı (nvm-sh/nvm GitHub reposu) -- sürüm numarası
# zamanla eskiyebilir, gerekirse burada güncellenmeli.
NVM_INSTALL_SCRIPT_URL = "https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.8/install.sh"
# Sabitlenmiş sha256 (ilk-kullanımda-güven: 18 Kas 2026'da iki AYRI indirme aynı özeti verdi, 17883 bayt). Sürüm değişirse ikisi birlikte güncellenir.
NVM_INSTALL_SCRIPT_SHA256 = "48a0eee9a60e07422dce0eb5774754c83889570ca1ee2566c516acbe8af03a9e"

# cli adı -> (PATH'teki/kurulacak binary adı, resmi npm paket adı) -- üçü de
# 2026-09-25'te doğrulandı: docs (claude), GitHub repo (codex, copilot).
NPM_INSTALLABLE: Dict[str, tuple] = {
    "claude": ("claude", "@anthropic-ai/claude-code"),
    "codex": ("codex", "@openai/codex"),
    "copilot": ("copilot", "@github/copilot"),
}
# cli adı -> (binary adı, kurulum script'i URL'i) -- script kendi --dir
# bayrağıyla TARGET_DIR/<binary> yoluna kuruyor (npm'in aksine bir "bin/"
# alt-dizini YOK, doğrudan INSTALL_DIR'in içine).
SCRIPT_INSTALLABLE: Dict[str, tuple] = {
    "agy": ("agy", "https://antigravity.google/cli/install.sh"),
}

ALL_CLIS = ("claude", "codex", "copilot", "agy")


def _run(argv: List[str], timeout: float) -> subprocess.CompletedProcess:
    """`subprocess.run(capture_output=True, text=True)` eşi; süre aşımında komutun KENDİ süreç grubu sonlandırılır:
    yalnız doğrudan çocuk öldürülünce `npm`/betik torunları sağ kalıp aynı prefix'e yazmayı sürdürüyordu (FED-21)."""
    return _run_grouped(argv, timeout=timeout, capture_output=True, text=True, stdin=subprocess.DEVNULL)


def cli_status(cli_name: str) -> Dict[str, Any]:
    """PATH'te/override'da var mı, claudeops mu kurdu. `has_token` desenindeki
    gibi (hosts.py) -- sır değil, tam yol dönmesi sorun değil."""
    settings = load_settings()
    bins = settings.get("provider_bin")
    raw = bins.get(cli_name) if isinstance(bins, dict) else None
    override = raw.strip() if isinstance(raw, str) else ""      # elle düzenlenmiş metin olmayan değer yok sayılır (`resolved_binary` ile aynı)
    on_path = shutil.which(cli_name)
    managed = bool((settings.get("cli_managed") or {}).get(cli_name))
    # Override yalnız gerçekten çalıştırılabilir bir dosyaya (ya da PATH'te bulunan bir ada) çözülüyorsa sayılır:
    # bayat yol eskiden "found: True" gösterip spawn'da "command not found" ile düşüyordu (review 2026-11-04 R-02).
    override_path = shutil.which(os.path.expanduser(override)) if override else None
    found_path = override_path or on_path
    return {
        "cli": cli_name,
        "found": bool(found_path),
        "path": found_path,
        "override_invalid": bool(override) and not override_path,
        "managed_by_claudeops": managed,
        "installable": cli_name in NPM_INSTALLABLE or cli_name in SCRIPT_INSTALLABLE,
        "manual_url": None,
    }


def all_cli_status() -> Dict[str, Dict[str, Any]]:
    return {name: cli_status(name) for name in ALL_CLIS}


def _ensure_node(lang: str) -> Optional[Dict[str, Any]]:
    """npm zaten PATH'teyse hiçbir şey yapmaz. Değilse -- nvm KURULU değilse
    önce resmi script'iyle kurar (TAMAMEN ~/.nvm altında, sudo yok, sistemin
    başka hiçbir yerine dokunmaz), sonra `nvm install --lts` ile bir Node
    sürümü kurar. Hata varsa `{"ok": False, "error": ...}` döner, her şey
    yolundaysa `None` (çağıran devam eder)."""
    if shutil.which("npm"):
        return None
    if not os.path.isfile(NVM_SH):
        if not shutil.which("curl"):
            return {"ok": False, "error": "curl bulunamadı -- nvm kurulamıyor" if lang == "tr"
                    else "curl not found -- can't install nvm"}
        # Boru yok: önce dosyaya indir (-f: HTTP hatasında dur), sonra çalıştır; yarım/hatalı indirme çalıştırılmaz.
        # Sürüm etiketi sabit (v0.40.8) ve indirilen dosyanın sha256'sı NVM_INSTALL_SCRIPT_SHA256 ile doğrulanır; uyuşmazsa çalıştırılmaz.
        os.makedirs(INSTALL_DIR, exist_ok=True)
        nvm_script = _temp_script("nvm")
        try:
            dl = _run(["curl", "-fsSL", NVM_INSTALL_SCRIPT_URL, "-o", nvm_script], timeout=60)
            if dl.returncode != 0:
                return {"ok": False, "error": (dl.stderr or "nvm indirme başarısız").strip()[-2000:]}
            import hashlib
            with open(nvm_script, "rb") as fh:
                got = hashlib.sha256(fh.read()).hexdigest()
            if got != NVM_INSTALL_SCRIPT_SHA256:      # özet tutmuyorsa ÇALIŞTIRMA (kurcalanmış/değişmiş indirme)
                return {"ok": False, "error": ("nvm kurulum betiğinin sha256'sı beklenenle uyuşmuyor, çalıştırılmadı" if lang == "tr"
                                               else "nvm install script sha256 mismatch, not executed") + f" ({got[:12]})"}
            r = _run(["bash", nvm_script], timeout=120)
        except subprocess.TimeoutExpired:
            return {"ok": False, "error": "nvm kurulumu zaman aşımına uğradı (120sn)" if lang == "tr"
                    else "nvm install timed out (120s)"}
        finally:
            try:
                os.remove(nvm_script)
            except OSError:
                pass
        if r.returncode != 0 or not os.path.isfile(NVM_SH):
            return {"ok": False, "error": (r.stderr or "nvm kurulumu başarısız").strip()[-2000:]}
    try:
        r = _run(["bash", "-c", f'source "{NVM_SH}" --no-use && nvm install --lts'], timeout=180)
    except subprocess.TimeoutExpired:
        return {"ok": False, "error": "Node.js kurulumu zaman aşımına uğradı (180sn)" if lang == "tr"
                else "Node.js install timed out (180s)"}
    if r.returncode != 0:
        return {"ok": False, "error": (r.stderr or "nvm install --lts başarısız").strip()[-2000:]}
    return None


def _run_npm(args: List[str], timeout: float) -> subprocess.CompletedProcess:
    """npm PATH'teyse doğrudan, değilse `_ensure_node()`'un kurduğu nvm/node'u
    nvm.sh source ederek kullanır -- ikisi de AYNI şekli (`CompletedProcess`)
    döner, çağıran hangi yoldan geldiğini bilmek zorunda kalmaz."""
    if shutil.which("npm"):
        return _run(["npm", *args], timeout=timeout)
    quoted = " ".join(shlex.quote(a) for a in args)
    return _run(
        ["bash", "-c", f'source "{NVM_SH}" --no-use && nvm use --lts >/dev/null && npm {quoted}'], timeout=timeout,
    )


def _temp_script(name: str) -> str:
    """Kurulum betiği için BENZERSİZ geçici yol (INSTALL_DIR altında, 0600): sabit `.install-<ad>.sh` eşzamanlı iki kurulumda
    birinin indirdiğini öbürünün silmesine/üzerine yazmasına yol açıyordu (review R-6)."""
    fd, path = tempfile.mkstemp(prefix=f".install-{name}-", suffix=".sh", dir=INSTALL_DIR)
    os.close(fd)
    return path


def _install_via_npm(binary_name: str, package: str, lang: str) -> Dict[str, Any]:
    node_err = _ensure_node(lang)
    if node_err is not None:
        return node_err
    os.makedirs(INSTALL_DIR, exist_ok=True)
    try:
        r = _run_npm(["install", "-g", "--prefix", INSTALL_DIR, package], timeout=300)
    except subprocess.TimeoutExpired:
        return {"ok": False, "error": "npm install zaman aşımına uğradı (300sn)" if lang == "tr"
                else "npm install timed out (300s)"}
    if r.returncode != 0:
        return {"ok": False, "error": (r.stderr or r.stdout or "npm install failed").strip()[-2000:]}
    return {"ok": True, "path": os.path.join(INSTALL_DIR, "bin", binary_name)}


def _install_via_script(binary_name: str, script_url: str, lang: str) -> Dict[str, Any]:
    if not shutil.which("curl"):
        return {"ok": False, "error": "curl bulunamadı" if lang == "tr" else "curl not found"}
    os.makedirs(INSTALL_DIR, exist_ok=True)
    script_path = _temp_script(binary_name)
    try:
        dl = _run(["curl", "-fsSL", script_url, "-o", script_path], timeout=60)
        if dl.returncode != 0:
            return {"ok": False, "error": (dl.stderr or "indirme başarısız").strip()[-2000:]}
        r = _run(["bash", script_path, "--dir", INSTALL_DIR], timeout=300)
    except subprocess.TimeoutExpired:
        return {"ok": False, "error": "kurulum zaman aşımına uğradı (300sn)" if lang == "tr"
                else "install timed out (300s)"}
    finally:
        try:
            os.remove(script_path)
        except OSError:
            pass
    if r.returncode != 0:
        return {"ok": False, "error": (r.stderr or r.stdout or "install script failed").strip()[-2000:]}
    return {"ok": True, "path": os.path.join(INSTALL_DIR, binary_name)}


def _seed_claude_tui_default(lang: str = "tr") -> None:
    """claude CLI'nin KENDİ `~/.claude/settings.json`'u -- claudeops'un
    `load_settings/save_settings`'inin yazdığı `CLAUDEOPS_DIR` altındaki
    ayrı dosyayla KARIŞTIRILMASIN, bambaşka bir dosya/amaç.

    `"tui"` anahtarı hiç yoksa `"default"` yazar. Nedeni (2026-09-30, ulak_31'de
    canlı bulundu+doğrulandı, bkz. DONE.md): claude'un "fullscreen" (=tmux
    alternate-screen) kararı, hiçbir ayar yoksa, kurulum-bazlı rastgele
    cache'lenen bir GrowthBook feature-gate'ine (`tengu_pewter_brook`)
    düşüyor -- bazı kurulumlar (ör. ulak_31) şansa bağlı olarak "true" bucket'ına
    düşüp tmux'ta gerçek scrollback'i kalıcı olarak kırıyor (TUI her tick'te
    kendi ekranını temizleyip yeniden çiziyor). `tui:"default"` bu gate'i hiç
    sormadan devre dışı bırakıyor -- izole testte hem TUI sağlam kaldı hem
    gerçek scrollback doğru birikti, hiçbir regresyon gözlenmedi. Kullanıcı
    zaten AÇIKÇA bir `tui` tercihi yazmışsa (ör. bilerek "fullscreen" seçmişse)
    dokunulmaz -- sadece anahtar YOKSA eklenir."""
    path = os.path.join(os.path.expanduser("~"), ".claude", "settings.json")
    from .atomic_json import LockError, atomic_write_json, file_lock
    try:
        with file_lock(path):   # oku-değiştir-yaz kendi eşzamanlı çağrılarımıza karşı kilitli (review 4 Kas R-10; Claude'un kendi yazımını kilitlemez)
            _ensure_tui_default_locked(path, atomic_write_json)
    except LockError:
        return                  # kurulumu bu yüzden başarısız ETME; dosyaya dokunulmaz


def _ensure_tui_default_locked(path: str, atomic_write_json: Any) -> None:
    try:
        if os.path.isfile(path):
            with open(path, encoding="utf-8") as f:
                data = json.load(f)
        else:
            data = {}
    except (OSError, json.JSONDecodeError):
        return  # bozuk/okunamıyor -- kurulumu bu yüzden başarısız ETME, sessizce atla
    if not isinstance(data, dict):
        return  # liste/sayı gibi beklenmedik içerik: TypeError ile kurulumu düşürme, dokunma (review 2026-11-04 4A R-06)
    if "tui" in data:
        return
    data["tui"] = "default"
    # Var olan dosyanın izni korunur (0600 kalır), yeni dosya 0600; tmp adı süreç/thread'e özel, fsync'li. Eskiden
    # `open(tmp, "w")` + `os.replace` izni umask'a (0664) düşürüyordu (review 2026-11-04, deepseek R-1/R-03).
    try:
        atomic_write_json(path, data, mode=None if os.path.exists(path) else 0o600)
    except OSError:
        pass


def install_cli(cli_name: str, lang: str = "tr") -> Dict[str, Any]:
    """Aynı anda TEK kurulum (hepsi aynı npm prefix'ini ve ayar anahtarlarını yazar): ikinci istek beklemez, hemen reddedilir."""
    from .atomic_json import LockError, _open_lock_file
    try:
        os.makedirs(INSTALL_DIR, exist_ok=True)
        fd = _open_lock_file(os.path.join(INSTALL_DIR, ".install.lock"))
    except (LockError, OSError) as e:
        return {"ok": False, "error": str(e)}
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return {"ok": False, "error": ("başka bir CLI kurulumu sürüyor" if lang == "tr"
                                            else "another CLI install is running")}
        return _install_cli_locked(cli_name, lang)
    finally:
        os.close(fd)        # kapatmak flock'u bırakır


def _install_cli_locked(cli_name: str, lang: str) -> Dict[str, Any]:
    """Zaten (BAŞKA bir yoldan) bulunmuşsa VE claudeops tarafından
    kurulmamışsa REDDEDER -- kullanıcının kendi kurduğu bir binary'nin
    üzerine asla yazmaz. claudeops'un KENDİ kurulumuysa tekrar çağrı = update
    (hem npm hem agy'nin script'i her seferinde en güncel sürümü çeker)."""
    if cli_name not in NPM_INSTALLABLE and cli_name not in SCRIPT_INSTALLABLE:
        return {"ok": False, "error": ("bu CLI için otomatik kurulum yok" if lang == "tr"
                                        else "no automated install for this CLI")}
    status = cli_status(cli_name)
    if status["found"] and not status["managed_by_claudeops"]:
        return {"ok": False, "error": ("zaten kurulu (claudeops tarafından kurulmadı, dokunulmuyor)"
                                        if lang == "tr" else
                                        "already installed (not by claudeops, leaving it alone)")}

    if cli_name in NPM_INSTALLABLE:
        binary_name, package = NPM_INSTALLABLE[cli_name]
        result = _install_via_npm(binary_name, package, lang)
    else:
        binary_name, script_url = SCRIPT_INSTALLABLE[cli_name]
        result = _install_via_script(binary_name, script_url, lang)
    if not result["ok"]:
        return result

    installed_path = result["path"]
    if not os.path.isfile(installed_path):
        return {"ok": False, "error": (f"kurulum bitti ama {installed_path} bulunamadı" if lang == "tr"
                                        else f"install finished but {installed_path} not found")}

    if cli_name == "claude":
        _seed_claude_tui_default(lang)

    settings = load_settings()
    save_settings({
        "provider_bin": {**(settings.get("provider_bin") or {}), cli_name: installed_path},
        "cli_managed": {**(settings.get("cli_managed") or {}), cli_name: "1"},
    })
    return {"ok": True, "path": installed_path}
