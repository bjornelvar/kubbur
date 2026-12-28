# Scenario for shot.sh: measures the binary in $KUBBUR. Software rendering on a
# Pi, so only compare the numbers with each other.
echo "PS1='%# '" > ~/.zshrc
seq 1 2000000 > /tmp/big.txt
echo "binary: $(stat -c %s "$KUBBUR") bytes"
for i in 1 2 3; do
  from=$(date +%s%N); "$KUBBUR" & APP=$!
  # Polled every 20 ms; xdotool's own --sync waits in steps of 0.5 s.
  until xdotool search --onlyvisible --name '^(~|app|Kubbur)$' >/dev/null 2>&1; do sleep 0.02; done
  echo "window after: $(( ($(date +%s%N) - from) / 1000000 )) ms"; sleep 1.5
  [[ $i == 3 ]] || { kill $APP; wait $APP 2>/dev/null; }
done
cpu() { awk '{print $14+$15}' /proc/$APP/stat; }
mem() { awk '/VmRSS/{print int($2/1024)}' /proc/$APP/status; }
a=$(cpu); sleep 5; echo "idle CPU over 5 s: $(( $(cpu) - a )) ticks"; echo "memory at start: $(mem) MB"
for i in 1 2 3; do
  rm -f /tmp/done; a=$(cpu)
  type_ 'time (cat /tmp/big.txt) 2>/tmp/t; date +%s%N > /tmp/done'; from=$(date +%s%N); key Return
  until [[ -s /tmp/done ]]; do sleep 0.05; done; sleep 0.5
  echo "cat of $(( $(stat -c %s /tmp/big.txt) / 1000000 )) MB: $(( ($(cat /tmp/done) - from) / 1000000 )) ms, $(( $(cpu) - a )) CPU ticks"
done
echo "memory after: $(mem) MB"
kill $APP
