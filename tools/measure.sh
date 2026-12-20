#!/usr/bin/env bash
# Measure what the desklet costs: CPU of xmas-tree and the extra CPU it makes Xorg and cinnamon spend, its memory
# (RSS and PSS) and how long it takes to show its first frame.
#
# CPU is read from /proc/<pid>/stat (utime + stime, all threads) at the start and the end of a sampling window and
# given in % of ONE core, and also as ms of CPU per frame actually drawn (the widget reports its frame count with
# XMAS_STATS=1, so dropped frames are seen) and an estimate of cycles per frame (CPU time x the clock of the core
# the widget last ran on, sampled each second). `pidstat` is not needed.
#
# Usage: tools/measure.sh [options] MODE
#   MODE
#     baseline   sample Xorg and cinnamon with no widget running
#     still      launch the widget (spin off), warm up, sample it together with Xorg and cinnamon, then stop it
#     spin       the same with XMAS_SPIN=1 (the tree turns)
#     ab         alternate baseline and widget runs (-n pairs, starting and ending with a baseline) and print the
#                widget's total cost: its own CPU + (Xorg, cinnamon) minus the mean of the neighbouring baselines.
#                Add -s to run the widget with spin.
#   Options
#     -t SECONDS  sampling window (default 60, or 30 for spin)
#     -w SECONDS  warm-up after launch before sampling (default 5)
#     -n PAIRS    pairs for `ab` (default 2)
#     -s          spin, for `ab`
#     -b PATH     the binary (default desklet/target/release/xmas-tree next to this script)
#
# Every line shows the power state, because "% of one core" swings with the clock: AC or battery, the power profile,
# the EPP, and the mean CPU clock (scaling_cur_freq over all cores, sampled each second of the window). Only compare
# runs made in the same power state. It also shows the machine's background: all-core busy (in % of one core,
# without xmas-tree) and the 1-minute load average.
#
# The script only ever stops the widget process it started itself (by PID). It refuses to run while another
# xmas-tree is running: a second launch would only forward to the first one (GApplication) and exit. It never
# changes the power profile or the governor.
set -euo pipefail
export LC_ALL=C

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bin="$here/../desklet/target/release/xmas-tree"
secs=""
warm=5
pairs=2
ab_spin=0
fps=20
while getopts "t:w:n:sb:h" opt; do
    case $opt in
        t) secs=$OPTARG ;;
        w) warm=$OPTARG ;;
        n) pairs=$OPTARG ;;
        s) ab_spin=1 ;;
        b) bin=$OPTARG ;;
        *) sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 2 ;;
    esac
done
shift $((OPTIND - 1))
mode=${1:-}
[[ $mode =~ ^(baseline|still|spin|ab)$ ]] || { echo "MODE must be baseline, still, spin or ab (-h for help)" >&2; exit 2; }

hz=$(getconf CLK_TCK)
xorg=$(pgrep -x Xorg | head -1)
cinn=$(pgrep -x cinnamon | head -1)
[[ -n $xorg && -n $cinn ]] || { echo "Xorg or cinnamon not found" >&2; exit 1; }

# utime + stime of a pid, in clock ticks (0 if it is gone)
ticks() { awk '{ sub(/^.*\) /, ""); print $12 + $13 }' "/proc/$1/stat" 2>/dev/null || echo 0; }
# all-core busy and total jiffies from /proc/stat
sys_busy() { awk '/^cpu / { t = 0; for (i = 2; i <= 9; i++) t += $i; print t - $5 - $6, t }' /proc/stat; }
smaps() { awk -v k="$2:" '$1 == k { print $2 }' "/proc/$1/smaps_rollup" 2>/dev/null || echo 0; }
pct() { awk -v a="$1" -v b="$2" -v s="$3" -v hz="$hz" 'BEGIN { printf "%.2f", (b - a) * 100 / (s * hz) }'; }
# mean clock over all cores now, in MHz
cur_mhz() { cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_cur_freq 2>/dev/null | awk '{ s += $1; n++ } END { printf "%d", n ? s / n / 1000 : 0 }'; }
# "AC|battery profile epp"
power_state() {
    local src=battery p epp
    for d in /sys/class/power_supply/*; do
        [[ $(cat "$d/type" 2>/dev/null) == Mains && $(cat "$d/online" 2>/dev/null) == 1 ]] && src=AC
    done
    p=$(powerprofilesctl get 2>/dev/null || echo "?")
    epp=$(cat /sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference 2>/dev/null || echo "?")
    echo "$src $p $epp"
}

# MHz of the core pid $1 last ran on (field 39 of /proc/<pid>/stat)
pid_mhz() {
    local cpu
    cpu=$(awk '{ sub(/^.*\) /, ""); print $37 }' "/proc/$1/stat" 2>/dev/null) || { echo 0; return; }
    awk '{ printf "%d", $1 / 1000 }' "/sys/devices/system/cpu/cpu$cpu/cpufreq/scaling_cur_freq" 2>/dev/null || echo 0
}

# sample N seconds: prints "app xorg cinnamon background load mhz app_mhz"
sample() {
    local app=$1 n=$2 a0 x0 c0 s0 a1 x1 c1 s1 mhz=0 amhz=0 i
    a0=$( [[ -n $app ]] && ticks "$app" || echo 0 ); x0=$(ticks "$xorg"); c0=$(ticks "$cinn"); s0=$(sys_busy)
    for ((i = 0; i < n; i++)); do
        sleep 1
        mhz=$((mhz + $(cur_mhz)))
        [[ -n $app ]] && amhz=$((amhz + $(pid_mhz "$app")))
    done
    a1=$( [[ -n $app ]] && ticks "$app" || echo 0 ); x1=$(ticks "$xorg"); c1=$(ticks "$cinn"); s1=$(sys_busy)
    local ap xp cp bg
    ap=$(pct "$a0" "$a1" "$n"); xp=$(pct "$x0" "$x1" "$n"); cp=$(pct "$c0" "$c1" "$n")
    # background = everything busy on the machine except the widget, in % of one core
    bg=$(awk -v s0="$s0" -v s1="$s1" -v ap="$ap" -v n="$(nproc)" 'BEGIN {
        split(s0, p, " "); split(s1, q, " ");
        printf "%.1f", (q[1] - p[1]) * 100 * n / (q[2] - p[2]) - ap }')
    echo "$ap $xp $cp $bg $(cut -d' ' -f1 /proc/loadavg) $((mhz / n)) $((amhz / n))"
}

# the last "stats" line the widget printed: "unix_ms frames"
last_stats() { awk '/xmas-tree: stats/ { split($3, a, "="); split($4, b, "="); u = a[2]; f = b[2] } END { print (u ? u : 0), (f ? f : 0) }' "$1"; }

check_free() {
    if pgrep -x xmas-tree >/dev/null; then
        echo "an xmas-tree is already running (pid $(pgrep -x xmas-tree | tr '\n' ' ')); stop it first" >&2
        exit 1
    fi
}


run_baseline() {
    local n=${secs:-60} pw
    check_free
    pw=$(power_state)
    read -r _ xp cp bg ld mhz _ < <(sample "" "$n")
    printf "baseline %3ss  %42s xorg %6s%%  cinnamon %6s%%  | %s %4s MHz | background %6s%%  load %s\n" \
        "$n" "" "$xp" "$cp" "$pw" "$mhz" "$bg" "$ld"
    LAST="$xp $cp"
}

run_widget() {
    local spin=$1 n=${secs:-} label=still pw log
    [[ $spin == 1 ]] && label=spin
    [[ -n $n ]] || { [[ $spin == 1 ]] && n=30 || n=60; }
    check_free
    [[ -x $bin ]] || { echo "no binary at $bin (cargo build --release -p app)" >&2; exit 1; }
    log=$(mktemp)
    local t0 pid first=-1 t cfg
    t0=$(date +%s%N)
    # an empty config dir: the widget starts from the default tree (no saved spin or position) and the real save file stays untouched
    cfg=$(mktemp -d)
    XDG_CONFIG_HOME=$cfg XMAS_SPIN=$spin XMAS_STATS=1 "$bin" >/dev/null 2>"$log" &
    pid=$!
    trap 'kill "$pid" 2>/dev/null || true; rm -rf "$log" "$cfg"' EXIT
    # first frame: the widget prints when its first paint is done (XMAS_STATS); an older build without the knob falls
    # back to "the window is viewable" (it is drawn before it is shown)
    local seen=""
    for _ in $(seq 1 500); do
        t=$(awk '/first paint at/ { split($NF, a, "="); print a[2]; exit }' "$log")
        if [[ -n $t ]]; then first=$((t - t0 / 1000000)); break; fi
        if [[ -z $seen ]] && xwininfo -name "Christmas tree" 2>/dev/null | grep -q IsViewable; then
            seen=$(date +%s%N)
        fi
        # no "first paint" line 1 s after the window became viewable: a build without XMAS_STATS
        if [[ -n $seen && $(date +%s%N) -gt $((seen + 1000000000)) ]]; then
            first="$(( (seen - t0) / 1000000 ))(viewable)"; break
        fi
        sleep 0.01
    done
    sleep "$warm"
    kill -0 "$pid" 2>/dev/null || { echo "xmas-tree (pid $pid) exited early" >&2; exit 1; }
    pw=$(power_state)
    local u0 f0 u1 f1
    read -r u0 f0 < <(last_stats "$log")
    read -r ap xp cp bg ld mhz amhz < <(sample "$pid" "$n")
    read -r u1 f1 < <(last_stats "$log")
    local rss pss anon fr
    rss=$(smaps "$pid" Rss); pss=$(smaps "$pid" Pss); anon=$(smaps "$pid" Anonymous)
    kill "$pid"; wait "$pid" 2>/dev/null || true
    rm -f "$log"
    trap - EXIT
    # frames actually drawn per second (20 = none dropped); 20 assumed for a build without XMAS_STATS
    fr=$(awk -v u0="$u0" -v u1="$u1" -v f0="$f0" -v f1="$f1" -v d="$fps" 'BEGIN {
        if (u1 > u0 && f1 > f0) printf "%.2f", (f1 - f0) * 1000 / (u1 - u0); else printf "%.2f", d }')
    printf "%-8s %3ss  app %6s%% (%5s fps drawn: %5s ms CPU/frame, ~%4.1f Mcycles/frame at %4s MHz)  xorg %6s%%  cinnamon %6s%%  | %s %4s MHz | rss %5.1f MB  pss %5.1f MB  anon %5.1f MB  first frame %s ms | background %6s%%  load %s\n" \
        "$label" "$n" "$ap" "$fr" "$(awk -v p="$ap" -v f="$fr" 'BEGIN { printf "%.2f", p * 10 / f }')" \
        "$(awk -v p="$ap" -v f="$fr" -v m="$amhz" 'BEGIN { print p * 10 / f * m / 1000 }')" "$amhz" \
        "$xp" "$cp" "$pw" "$mhz" "$(awk -v k="$rss" 'BEGIN{print k/1024}')" \
        "$(awk -v k="$pss" 'BEGIN{print k/1024}')" "$(awk -v k="$anon" 'BEGIN{print k/1024}')" "$first" "$bg" "$ld"
    LAST="$ap $xp $cp $fr"
    sleep 2 # let Xorg and cinnamon settle before the next run
}

case $mode in
    baseline) run_baseline ;;
    still) run_widget 0 ;;
    spin) run_widget 1 ;;
    ab)
        bx=(); bc=(); wa=(); wx=(); wc=(); wf=()
        run_baseline; read -r x c <<<"$LAST"; bx+=("$x"); bc+=("$c")
        for _ in $(seq 1 "$pairs"); do
            run_widget "$ab_spin"; read -r a x c f <<<"$LAST"; wa+=("$a"); wx+=("$x"); wc+=("$c"); wf+=("$f")
            run_baseline; read -r x c <<<"$LAST"; bx+=("$x"); bc+=("$c")
        done
        # each widget run is compared with the mean of the baselines just before and after it
        awk -v bx="${bx[*]}" -v bc="${bc[*]}" -v wa="${wa[*]}" -v wx="${wx[*]}" -v wc="${wc[*]}" -v wf="${wf[*]}" 'BEGIN {
            n = split(wa, A, " "); split(wx, X, " "); split(wc, C, " "); split(bx, BX, " "); split(bc, BC, " ");
            split(wf, F, " ");
            for (i = 1; i <= n; i++) {
                dx = X[i] - (BX[i] + BX[i + 1]) / 2; dc = C[i] - (BC[i] + BC[i + 1]) / 2;
                printf "pair %d: app %.2f + xorg %+.2f + cinnamon %+.2f = %.2f %% of one core (%.2f fps: %.2f ms CPU/frame)\n",
                    i, A[i], dx, dc, A[i] + dx + dc, F[i], (A[i] + dx + dc) * 10 / F[i];
                sa += A[i]; sx += dx; sc += dc; sf += F[i]; tt[i] = A[i] + dx + dc;
            }
            t = (sa + sx + sc) / n; lo = hi = tt[1];
            for (i = 2; i <= n; i++) { if (tt[i] < lo) lo = tt[i]; if (tt[i] > hi) hi = tt[i] }
            printf "MEAN  : app %.2f + xorg %+.2f + cinnamon %+.2f = %.2f %% of one core (spread %.2f..%.2f; %.2f ms CPU/frame)\n",
                sa / n, sx / n, sc / n, t, lo, hi, t * 10 / (sf / n);
        }'
        ;;
esac
