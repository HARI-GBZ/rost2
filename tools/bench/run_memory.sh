#!/bin/bash
# What does `run` leave in memory next to the node? Starts 10 static_transform_publisher
# nodes with each tool, 3 rounds, and adds up the memory (PSS: shared pages counted once)
# of every process that is not a node. Kills those nodes afterwards, so use a container:
#   docker run --rm --network none -v $PWD/target/release/rost2:/rost2:ro -v $PWD/tools:/tools:ro \
#     rost2-test:lyrical-full bash /tools/bench/run_memory.sh
source /opt/ros/*/setup.bash
ROST2=${ROST2:-/rost2}
NODE=$(ros2 pkg prefix tf2_ros)/lib/tf2_ros/static_transform_publisher
report() {
  python3 - "$1" "$ROST2" <<'P'
import os, sys
nodes, extra = [], []
for d in filter(str.isdigit, os.listdir('/proc')):
    try:
        a = open(f'/proc/{d}/cmdline').read().split('\0')
        pss = next(int(l.split()[1]) for l in open(f'/proc/{d}/smaps_rollup') if l.startswith('Pss:')) / 1024
    except (OSError, StopIteration):
        continue
    if a[0].endswith('/static_transform_publisher'):
        nodes.append(pss)
    elif 'run' in a and (a[0] == sys.argv[2] or any(x.endswith('/ros2') for x in a[:2])):
        extra.append(pss)
print(f'{sys.argv[1]:10} {len(nodes)} nodes {sum(nodes):4.0f} MB | {len(extra):2} extra processes {sum(extra):4.0f} MB')
P
}
measure() {
  local name=$1; shift
  for i in {0..9}; do "$@" --frame-id a --child-frame-id b$i >/dev/null 2>&1 & done
  sleep 6; report "$name"
  pkill -INT -f static_transform_publisher; sleep 1; pkill -9 -f static_transform_publisher; sleep 1
}
for round in 1 2 3; do
  measure "ros2 run" ros2 run tf2_ros static_transform_publisher
  measure "rost2 run" "$ROST2" run tf2_ros static_transform_publisher
  measure "directly" "$NODE"
done 2>/dev/null
