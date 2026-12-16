import json
import pathlib
import sys


def main() -> int:
    schema = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
    synthetic = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")

    body = schema["properties"]
    outer = body["outer_mcp_methods"]["properties"]
    leaked = [name for name in outer if str(name).startswith("inner_")]
    if leaked:
        print(f"INVARIANT_VIOLATION: inner_* tools in the outer schema: {leaked}", file=sys.stderr)
        return 1

    ops = list(body["layer2_kernel_ops"]["properties"].keys())
    missing_synthetic = [op for op in ops if f'"{op}"' not in synthetic]
    if missing_synthetic:
        print(f"PARITY_ERROR: synthetic mobile missing {missing_synthetic}", file=sys.stderr)
        return 1

    codes = body["handshake_codes"]["properties"]
    expected = {"synthetic": 1, "reroute": 0}
    for name, code in expected.items():
        got = codes.get(name, {}).get("const")
        if got != code:
            print(f"PARITY_ERROR: handshake {name} is {got}, expected {code}", file=sys.stderr)
            return 1

    print(f"OK: {len(ops)} kernel ops, {len(outer)} outer methods")
    return 0


if __name__ == "__main__":
    sys.exit(main())
