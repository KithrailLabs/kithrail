#!/bin/sh
# An offline App Server fixture for verify_account_pool.py. Only copied into
# an ephemeral, networkless Linux VM. Never install this on a workstation.
set -eu
[ -f /.test-peer ] && [ -f /.kithrail-guest ] && [ "$(ls -1 /sys/class/net)" = lo ] || exit 1
[ "$CODEX_HOME" = /tmp/node/codex-login ] || exit 1
workdir=$(pwd)
case "$workdir" in *[!a-zA-Z0-9_./-]*) exit 1 ;; esac
cd "$CODEX_HOME"
[ ! -f violation ] || exit 1
fail() { touch violation; exit 1; }
model=
while IFS= read -r request; do
    case "$request" in
        *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
        *'"method":"initialized"'*) ;;
        *'"method":"account/read"'*) echo '{"id":2,"result":{"account":{"type":"chatgpt"},"userId":"offline-test-user"}}' ;;
        *'"method":"account/rateLimits/read"'*)
            now=$(date +%s)
            used=0
            reset=0
            ordinary_reset=$((now+18000))
            if [ -f reset ]; then read -r reset < reset; fi
            if [ "$now" -lt "$reset" ]; then
                touch denied
                allowed=false
                meter=100
            else
                allowed=true
                meter=21
                if [ -f second ]; then used=27; fi
                reset=$((now+3600))
            fi
            # A model-specific window can be exhausted while the summary
            # still allows ordinary use. No credit redemption is accepted.
            printf '{"id":3,"result":{"accountId":"offline-test-workspace","ordinaryUsageAllowed":true,"rateLimitResetCredits":{"credits":[{"id":"unspent"}]},"rateLimits":{"primary":{"usedPercent":%s,"windowDurationMins":300,"resetsAt":%s},"secondary":{"usedPercent":35,"windowDurationMins":10080}},"rateLimitsByLimitId":{"test-model":{"limitId":"test-model","primary":{"usedPercent":%s,"windowDurationMins":60,"resetsAt":%s}}}}}\n' "$used" "$ordinary_reset" "$meter" "$reset"
            ;;
        *'"method":"model/list"'*)
            case "$request" in
                *'"cursor":null'*) echo '{"id":4,"result":{"data":[{"model":"one","inputModalities":["text","image"]},{"model":"auto","inputModalities":["text"]}],"nextCursor":"more"}}' ;;
                *'"cursor":"more"'*) echo '{"id":5,"result":{"data":[{"model":"two","inputModalities":["text"]},{"model":"three","inputModalities":["text"]},{"model":"unlisted","hidden":true,"inputModalities":["text"]}],"nextCursor":null}}' ;;
                *) fail ;;
            esac
            ;;
        *'"method":"thread/start"'*)
            [ "$allowed" = true ] || fail
            case "$request" in
                *'"model":"one"'*) model=one ;;
                *'"model":"two"'*) model=two ;;
                *'"model":"three"'*) model=three ;;
                *) fail ;;
            esac
            printf '{"id":4,"result":{"thread":{"id":"test","ephemeral":true,"turns":[],"modelProvider":"openai","cwd":"%s"},"cwd":"%s","modelProvider":"openai","model":"%s","approvalPolicy":"never","sandbox":{"type":"readOnly","networkAccess":false}}}\n' "$workdir" "$workdir" "$model"
            ;;
        *'"method":"turn/start"'*)
            [ -n "$model" ] && [ ! -f "intro-$model" ] || fail
            case "$request" in
                *codex-included*|*project-content*) fail ;;
                *'"outputSchema"'*'"presentation"'*) ;;
                *) fail ;;
            esac
            for field in first_name last_name avatar; do
                case "$request" in
                    *'"outputSchema"'*"\"$field\""*) ;;
                    *) fail ;;
                esac
            done
            touch "intro-$model"
            if [ -f /.test-provider-slots ]; then
                # Only the first two turns may overlap. The host lowers
                # the limit to one before either has time to finish.
                if mkdir first-turn 2>/dev/null; then
                    sleep 7
                    [ -d second-turn ] || fail
                    touch first-finished
                elif mkdir second-turn 2>/dev/null; then
                    sleep 12
                    touch second-finished
                else
                    [ -f first-finished ] && [ -f second-finished ] || fail
                fi
            elif [ ! -f reset ]; then
                printf '%s\n' "$(($(date +%s)+15))" > reset
            else
                # A real denial followed by a scheduled reset is required.
                [ -f denied ] || fail
                touch second
            fi
            cat "/.reply-$model"
            ;;
        *) fail ;;
    esac
done
