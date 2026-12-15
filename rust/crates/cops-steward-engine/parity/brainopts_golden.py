#!/usr/bin/env python3
"""C8d G8b: `fixtures/brainopts_golden.json` = Python `web_steward._brain_ucli_opts` (GERÇEK işlev) için `(opts, model, err)` + dış dünya
çağrı günlüğü: doğrulayıcıya giden ham seçenekler, hizmet kataloğu/varsayılan model çağrıldı mı, talimat denetiminin çalışma alanı, günlük
olayları. Dış dünya yamalı: `provider.validate_cli_opts` (senaryoya göre `(opts, err)`), `settings.ucli_services`, `ws.default_model_for`,
`ucli_provider.instructions_check`, `sw.log_event`. Ağ/dosya YOK.
Kullanım: `ORACLE_PY=<main py/> PYTHONHASHSEED=0 python3 -I parity/brainopts_golden.py` (ORACLE_PY yoksa bu çalışma ağacının py/si)."""
import json, os, site, sys, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
if os.environ.get("ORACLE_PY"):
    env.PY = os.path.abspath(os.environ["ORACLE_PY"])
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
from claudeops import settings as settings_mod  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402
from claudeops.providers import ucli_provider  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/brainopts_golden.json")
CASES = []
CFG = dict(sid="default", brain_name="degnekci", brain_service="claude", brain_max_cost_usd="1.0")
OK = {"opts": {"service": "claude", "max_cost_usd": 1.0}, "err": ""}


def case(name, model="", workspace="/ws/brain", validate=None, services=None, default_model="sonnet-d", instr=None, **cfg):
    c = dict(CFG, **cfg)
    CASES.append({"name": name, "cfg": c, "model": model, "workspace": workspace, "validate": validate or OK,
                  "services": services if services is not None else [], "default_model": default_model, "instr": instr})


def lst(*pairs):
    return [{"id": i, "models": m} for i, m in pairs]


S = lst(("evren", ["glm-5.3", "kimi-k3"]), ("claude", ["claude-sonnet-5-5", "claude-opus-5-5"]), ("deepx", []), ("nomodels", None), ("kimi", ["kimi-k3", "kimi-k2"]))
# ── doğrulayıcı reddi ──
case("validate_error", validate={"opts": {"service": "claude"}, "err": "ucli: anahtar yok"})
case("validate_error_keeps_model", model="m-in", validate={"opts": {"service": "x"}, "err": "max_cost_usd 0-100 USD arası"})
case("validate_error_unicode", validate={"opts": {}, "err": "geçersiz çğış"})
# ── model verildi ──
case("model_given_no_services_call", model="my-model", services=S)
case("model_given_evren", model="my-model", validate={"opts": {"service": "evren"}, "err": ""}, services=S)
# ── model boş, hizmet claude/diğer: hizmetin ilk modeli ──
case("claude_first_model", services=S)
case("unknown_service_evren2", services=S, validate={"opts": {"service": "evren2"}, "err": ""})
case("other_service_first_model", services=S, validate={"opts": {"service": "kimi"}, "err": ""})
case("service_deepx_no_models", services=S, validate={"opts": {"service": "deepx"}, "err": ""})
case("service_nomodels_null", services=S, validate={"opts": {"service": "nomodels"}, "err": ""})
case("service_unknown", services=S, validate={"opts": {"service": "yok"}, "err": ""})
case("service_duplicate_first_empty", services=lst(("dup", []), ("dup", ["m1"])), validate={"opts": {"service": "dup"}, "err": ""})
case("service_duplicate_first_full", services=lst(("dup", ["a", "b"]), ("dup", [])), validate={"opts": {"service": "dup"}, "err": ""})
case("service_empty_catalog", services=[])
# ── hizmet Evren / yok: varsayılan model ──
case("evren_default_model", services=S, validate={"opts": {"service": "evren"}, "err": ""})
case("no_service_key_default_model", services=S, validate={"opts": {"max_cost_usd": 2.0}, "err": ""})
case("empty_service_default_model", services=S, validate={"opts": {"service": ""}, "err": ""})
case("null_service_default_model", services=S, validate={"opts": {"service": None}, "err": ""})
case("empty_opts_default_model", services=S, validate={"opts": {}, "err": ""}, default_model="")
case("default_model_empty_string", services=S, validate={"opts": {"service": "evren"}, "err": ""}, default_model="")
# ── doğrulayıcı sözlüğü beklenmedik türde hizmet ──
case("service_int", services=S, validate={"opts": {"service": 5}, "err": ""})
case("service_zero", services=S, validate={"opts": {"service": 0}, "err": ""})
case("service_true", services=S, validate={"opts": {"service": True}, "err": ""})
case("service_list", services=S, validate={"opts": {"service": ["a", 1]}, "err": ""})
# ── ham seçenekler: hizmet adı kırpma/küçültme, tavan ──
case("svc_empty_means_claude", brain_service="", services=S)
case("svc_spaces_stay_empty", brain_service="   ", services=S)
case("svc_upper_stripped", brain_service="  CLAUDE \n", services=S)
case("svc_turkish", brain_service="İÇİ", services=S, validate={"opts": {"service": "i̇çi̇"}, "err": ""})
case("svc_tab_nbsp", brain_service=" Evren\t", services=S, validate={"opts": {"service": "evren"}, "err": ""})
case("svc_sigma", brain_service="ΣΑΣ", services=S)
for tag, usd in (("zero", "0"), ("neg", "-1"), ("small", "0.25"), ("big", "100.5"), ("inf", "inf"), ("nan", "nan"), ("tiny", "1e-05"),
                 ("int_like", "3"), ("negzero", "-0.0")):
    case(f"cost_{tag}", brain_max_cost_usd=usd, services=S)
# ── talimat denetimi ──
case("instr_over_true", instr={"files": [{"over": True}]}, model="m")
case("instr_over_false", instr={"files": [{"over": False}]}, model="m")
case("instr_mixed_second_over", instr={"files": [{"over": False}, {}, {"over": 1}]}, model="m")
case("instr_all_falsy", instr={"files": [{"over": 0}, {"over": None}, {"over": ""}, {"over": []}, {}]}, model="m")
case("instr_truthy_str", instr={"files": [{"over": "x"}]}, model="m")
case("instr_no_files_key", instr={"nofiles": True}, model="m")
case("instr_empty_files", instr={"files": []}, model="m")
case("instr_raises", instr={"raise": True}, model="m")
case("instr_log_raises", instr={"files": [{"over": True}], "log_raises": True}, model="m")
case("instr_workspace_unicode", workspace="/çalışma/ç", instr={"files": [{"over": True}]}, model="m")
case("instr_custom_sid_name", sid="iso", brain_name="degnekci_iso", instr={"files": [{"over": True}]}, model="m")
case("instr_after_default_model", instr={"files": [{"over": True}]}, services=S, validate={"opts": {"service": "evren"}, "err": ""})
case("instr_after_first_model", instr={"files": [{"over": True}]}, services=S)
case("instr_not_reached_on_error", instr={"files": [{"over": True}]}, validate={"opts": {}, "err": "x"})
case("instr_not_reached_no_models", instr={"files": [{"over": True}]}, services=S, validate={"opts": {"service": "deepx"}, "err": ""})


def run(c):
    calls = {"raw": None, "validate_n": 0, "services_called": False, "default_called": False, "instr_ws": None, "log": []}

    def validate_cli_opts(raw):
        calls["validate_n"] += 1
        calls["raw"] = {"service": raw["service"], "max_cost_usd": (repr(raw["max_cost_usd"]) if "max_cost_usd" in raw else None),
                        "keys": list(raw)}
        v = c["validate"]
        return (json.loads(json.dumps(v["opts"])), v["err"])

    def ucli_services():
        calls["services_called"] = True
        return json.loads(json.dumps(c["services"]))

    def default_model_for(provider):
        calls["default_called"] = True
        return c["default_model"]

    def instructions_check(workspace):
        calls["instr_ws"] = workspace
        i = c["instr"]
        if i is None:
            return {"files": []}
        if i.get("raise"):
            raise RuntimeError("boom")
        return json.loads(json.dumps(i))

    def log_event(event, **kw):
        calls["log"].append([event, kw.get("paths"), kw.get("name"), kw.get("workspace")])
        if (c["instr"] or {}).get("log_raises"):
            raise OSError("log")

    saved = (settings_mod.ucli_services, ws.default_model_for, ucli_provider.instructions_check, sw.log_event)
    settings_mod.ucli_services, ws.default_model_for, ucli_provider.instructions_check, sw.log_event = (
        ucli_services, default_model_for, instructions_check, log_event)
    try:
        cfg = sw.Config(**dict(c["cfg"], brain_max_cost_usd=float(c["cfg"]["brain_max_cost_usd"])))
        provider = types.SimpleNamespace(validate_cli_opts=validate_cli_opts)
        opts, model, err = ws._brain_ucli_opts(cfg, provider, c["model"], c["workspace"])
    finally:
        settings_mod.ucli_services, ws.default_model_for, ucli_provider.instructions_check, sw.log_event = saved
    return {"opts": opts, "model": model, "err": err, "calls": calls}


for c in CASES:
    c["want"] = run(c)
json.dump(CASES, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(CASES))
