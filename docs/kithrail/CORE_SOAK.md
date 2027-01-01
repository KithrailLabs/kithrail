# Core reliability and host sleep

The [three-peer exercise](../verification.md#record-an-independent-core-reliability-check) tests local replication, disruption and encrypted recovery. It uses disposable identities, no providers, no wallet and no outside connections. Use a trusted Linux or macOS machine with Python 3.11 or newer. Leave its normal resource and sleep controls in place. Choose a host that can stay awake for a continuous seven-day run.

## Run and check

Set `BIN` to the directory containing a verified `kithraild` and `PRIVATE` to a new owner-only directory on temporary storage outside the checkout. Run from the matching source tree. Each run needs a fresh output path.

```sh
python3 -IB scripts/verify_core_soak.py run --binary "$BIN/kithraild" \
  --report "$PRIVATE/core.jsonl" --stop-file "$PRIVATE/stop"
```

Store the printed `trace_sha256` independently. To verify on another machine, supply the original daemon file and that separately retained pin as `TRACE_SHA256`. The checker reads the files without launching the daemon.

```sh
python3 -IB scripts/verify_core_soak.py check --binary "$BIN/kithraild" \
  --report "$PRIVATE/core.jsonl" --sha256 "$TRACE_SHA256"
```

Only a successful strict check with `release_eligible` set to `true` qualifies this local duration test. A quick rehearsal can use `--seconds 90 --interval 1 --disrupt-every 3` on `run` and `--allow-short` on `check`. It gets no seven-day credit. A stop request or a missing final record leaves the run incomplete. Start again with a fresh profile and report. Never concatenate runs.

## Recover evidence after a suspension

If the host sleeps, the processes can continue after waking. Let the round sequence and backup checks finish. A timing interruption makes `run` and `check` return a nonzero exit status even if recovery succeeded. When a complete trace is available, use a separate check to retain the recovery evidence.

```sh
python3 -IB scripts/verify_core_soak.py recovery --binary "$BIN/kithraild" \
  --report "$PRIVATE/core.jsonl" --sha256 "$TRACE_SHA256"
```

A successful `recovery` result always says `verified recovery only` and sets `release_eligible` to `false`. The checker still verifies the pinned executable, trace integrity, required active duration, writing and interruption schedules, three histories, wrong-device denial, offline restore and storage bounds. Failure of any of those checks invalidates the evidence. Repeat the full exercise on an uninterrupted host to qualify.

## Read the timing report

Version 2 pairs Python monotonic time with a clock that advances during system suspension. It uses `CLOCK_MONOTONIC_RAW` on macOS and `CLOCK_BOOTTIME` on Linux. At each round and after recovery, the runner also records UTC wall time. It omits the machine's absolute uptime.

| Measurement | Meaning |
| --- | --- |
| `seconds` | Active time for the scheduled exercise, before final verification |
| `verification_ms` | Additional awake time spent comparing history and restoring the backup |
| `continuous_ms` | Elapsed time through recovery, including host sleep |
| `suspended_ms` | Maximum observed excess of continuous time over active time, with a 4 ms allowance for clock sampling and rounding |
| `suspension_windows` | Observation intervals with newly detected suspended time. Several sleeps can occur between samples |
| `wall_elapsed_ms` | Wall time through recovery |
| `wall_difference_ms` | Legacy whole-second wall comparison against scheduled active time, including final verification |
| `interruptions` | Timing failures, including detected sleep, wall changes and long recovery |

Host suspension beyond the sampling allowance, a wall clock moving backward or jumping by more than two seconds between readings, or more than five minutes spent on final recovery prevents qualification. The original whole-run wall tolerance of two seconds early to five minutes late also applies.

Version 1 evidence has only wall endpoints. Its original checks remain available for comparison. Clock drift, a suspended host and slow final verification cannot be separated from those endpoints. Version 1 cannot establish the version 2 continuity requirement. A retained digest detects changes after capture. Trust in the recording host and independent physical-machine trials are still required.
