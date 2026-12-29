#!/bin/bash
# Debug script: monitor what connects to trojan-go SOCKS5 port (11031)
# and causes "failed to detect proxy protocol type | EOF" errors
#
# Uses strace to capture every accept() call on the trojan-go process

TROJAN_PID=$(pgrep trojan-go | head -1)
[ -z "$TROJAN_PID" ] && { echo "trojan-go not running"; exit 1; }

DEBUG_LOG=/home/devcloud/.haiobypass/accept-debug.log
echo "=== Monitoring trojan-go PID=$TROJAN_PID on port 11031 ===" | tee -a "$DEBUG_LOG"
echo "Logging to $DEBUG_LOG" | tee -a "$DEBUG_LOG"

sudo strace -e trace=accept4 -f -p "$TROJAN_PID" -v 2>&1 | while IFS= read -r line; do
  # Extract source port from strace output like: sin_port=htons(58894)
  if echo "$line" | grep -q "sin_port=htons("; then
    src_port=$(echo "$line" | grep -oP 'htons\(\K\d+')
    timestamp=$(date '+%Y/%m/%d %H:%M:%S')
    
    echo "[$timestamp] accept() from port $src_port" | tee -a "$DEBUG_LOG"
    
    # Try to resolve the process by checking all fds for this connection
    # The connection should still be visible in /proc/net/tcp
    port_hex=$(printf "%04X" "$src_port")
    swab_hex=$(echo "$port_hex" | sed 's/\(..\)\(..\)/\2\1/')
    
    # Check the ESTAB entry in /proc/net/tcp for this source port
    entry=$(grep ":${swab_hex}" /proc/net/tcp 2>/dev/null | grep "2B17")
    if [ -n "$entry" ]; then
      inode=$(echo "$entry" | awk '{print $10}')
      # Search all PIDs for this socket inode
      found=0
      for p in /proc/[0-9]*/fd/*; do
        link=$(readlink "$p" 2>/dev/null)
        if [ "$link" = "socket:[$inode]" ]; then
          pid=$(echo "$p" | cut -d/ -f3)
          comm=$(cat /proc/$pid/comm 2>/dev/null)
          cmdline=$(cat /proc/$pid/cmdline 2>/dev/null | tr '\0' ' ' | head -c 200)
          echo "  SOURCE PID=$pid ($comm): $cmdline" | tee -a "$DEBUG_LOG"
          found=1
          break
        fi
      done
      if [ "$found" -eq 0 ]; then
        echo "  SOURCE: process already closed (health probe)" | tee -a "$DEBUG_LOG"
      fi
    fi
  fi
done
