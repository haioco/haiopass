#!/bin/bash
# Monitor connections to trojan-go SOCKS5 port and log source process info
# Useful for debugging "failed to detect proxy protocol type | EOF" errors

TROJAN_LOG=/home/devcloud/.haiobypass/trojan.log
MONITOR_LOG=/home/devcloud/.haiobypass/conn-monitor.log
TROJAN_PORT=11031
PID=113373

log() {
  echo "[$(date '+%Y/%m/%d %H:%M:%S')] $*" >> "$MONITOR_LOG"
}

log "=== Monitor started ==="

# Use inotify to watch the log for new EOF errors
while true; do
  # Check the last line of the trojan log for new EOF errors
  last_error=$(grep -a "failed to detect proxy protocol type | EOF" "$TROJAN_LOG" 2>/dev/null | tail -1)
  
  if [ -n "$last_error" ]; then
    # Get the timestamp from the error
    error_time=$(echo "$last_error" | grep -oP '\d{4}/\d{2}/\d{2} \d{2}:\d{2}:\d{2}')
    
    # Check recent connections to the trojan port using ss
    log "--- EOF error detected at $error_time ---"
    log "Connections to port $TROJAN_PORT:"
    
    # Check TIME_WAIT and CLOSE_WAIT sockets
    ss -tnp state time-wait "src :$TROJAN_PORT" 2>/dev/null | while read line; do
      log "  TIME_WAIT: $line"
    done
    
    ss -tnp state close-wait "src :$TROJAN_PORT" 2>/dev/null | while read line; do
      log "  CLOSE_WAIT: $line"
    done
    
    # Show established connections
    ss -tnp "src :$TROJAN_PORT" 2>/dev/null | grep -v Process | grep -v State | while read line; do
      log "  ESTAB: $line"
    done
    
    # Check if there are any processes with sockets in TIME_WAIT
    # by checking /proc/net/tcp
    for entry in $(awk '{print $2}' /proc/net/tcp 2>/dev/null | grep -v local_address | grep ":2b17$"); do
      port_hex=$(echo "$entry" | cut -d: -f2)
      port_dec=$((16#$port_hex))
      if [ "$port_dec" = "$TROJAN_PORT" ]; then
        #source_port_hex=$(echo "$entry" | cut -d: -f1 | cut -d' ' -f1)
        # Try to find the owning process
        inode=$(grep "$entry" /proc/net/tcp 2>/dev/null | awk '{print $10}')
        if [ -n "$inode" ]; then
          for p in /proc/[0-9]*/fd/*; do
            link=$(readlink "$p" 2>/dev/null)
            if [[ "$link" == "socket:[$inode]" ]]; then
              pid=$(echo "$p" | cut -d/ -f3)
              comm=$(cat /proc/$pid/comm 2>/dev/null)
              cmdline=$(cat /proc/$pid/cmdline 2>/dev/null | tr '\0' ' ' | head -c 100)
              log "  SOURCE PID=$pid COMM=$comm CMD=$cmdline"
            fi
          done
        fi
      fi
    done
    
    log "---"
  fi
  
  sleep 2
done
