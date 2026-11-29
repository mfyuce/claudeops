"""`perf_readers.rs`in Python yarısı: sentetik transkript ve süreç kayıtlarını üretir, aynı okumaları ölçer.
Kullanım: perf_readers.py <geçici dizin> <canlı pid> <procStart>. Çıktı: tek JSON satırı {ad: [ms, sonuç]}."""
import json
import os
import statistics
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

root, pid, start = sys.argv[1], int(sys.argv[2]), sys.argv[3]
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), *[".."] * 5, "py"))
from claudeops import bg_work  # noqa: E402
from claudeops.providers import claude_provider as cp  # noqa: E402

now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
answer = json.dumps({"type": "assistant", "timestamp": now, "effort": "high",
                     "message": {"model": "claude-sonnet-5-5", "usage": {"input_tokens": 7},
                                 "content": [{"type": "text", "text": "ölçüm " * 60}]}}, ensure_ascii=False) + "\n"
other = json.dumps({"type": "user", "timestamp": now, "message": {"content": "ç" * 900}}, ensure_ascii=False) + "\n"


def write(name, lines):
    with open(os.path.join(root, name), "w", encoding="utf-8") as f:
        f.writelines(lines)


rows = 64 * 1024 * 1024 // len(other.encode())
write("kuyruk.jsonl", [other] * rows + [answer])                      # 64 MiB, yanıt en sonda
window = 7 * 1024 * 1024 // len(other.encode())
write("geride.jsonl", [other] * rows + [answer] + [other] * window)   # yanıt ~7 MiB geride
sessions = os.path.join(root, "home", ".claude", "sessions")
os.makedirs(sessions, exist_ok=True)
for i in range(20):
    with open(os.path.join(sessions, f"{pid if i == 0 else (1 << 22) + i}.json"), "w") as f:
        json.dump({"pid": pid if i == 0 else (1 << 22) + i, "sessionId": f"s{i}", "status": "busy", "procStart": start}, f)


def measure(fn):
    times, result = [], None
    fn()      # ısınma (sayfa önbelleği)
    for _ in range(15):
        t = time.perf_counter()
        result = fn()
        times.append((time.perf_counter() - t) * 1000)
    return [statistics.median(times), result]


tail, back = Path(root, "kuyruk.jsonl"), Path(root, "geride.jsonl")
print(json.dumps({
    "model_son": measure(lambda: cp.last_assistant_model(tail)),
    "model_geride": measure(lambda: cp.last_assistant_model(back)),
    "istek_zamani_geride": measure(lambda: cp.last_real_request_epoch(back) is not None),
    "arka_plan_kuyrugu": measure(lambda: bg_work.transcript_pending_path(str(tail))),
    "surec_kaydi_20": measure(lambda: bg_work.session_record_status(sessions, "s0")),
}))
