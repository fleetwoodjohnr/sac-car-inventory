# Let phones open the Inventory Manager at http(s)://sac-car-inventory.local with no port number.
#
# 1. Normal programs may use ports from 80 up (Fedora reserves ports below 1024 for root), so
#    the app can serve the standard web ports without running as an administrator.
# 2. The firewall lets in the app's ports and mDNS (5353/udp), which is how phones find the
#    .local name.
#
# The RPM runs this after installing or updating ($1 is set); the app runs it through pkexec
# when an administrator presses "Allow phones to connect" (no $1, ports in the environment).
# A new install ($1 is 1) gets a new install id: the app moves data an earlier, removed install
# left behind aside, so it starts fresh. Updates keep the id; updating a copy from before
# install ids marks its data as kept.
if [ -n "$1" ]; then
  id=/var/lib/com.surrattauto.inventory/install-id
  mkdir -p "${id%/*}"
  if [ "$1" = 1 ]; then
    cat /proc/sys/kernel/random/uuid > "$id"
  elif [ ! -s "$id" ]; then
    echo "kept-$(cat /proc/sys/kernel/random/uuid)" > "$id"
  fi
fi
http=${SAC_HTTP_PORT:-80}
https=${SAC_HTTPS_PORT:-443}
low=$(( http < https ? http : https ))
failed=0
knob=/proc/sys/net/ipv4/ip_unprivileged_port_start
cur=$(cat "$knob" 2>/dev/null || echo 1024)
if [ "$low" -lt "$cur" ]; then
  # Now, and (through systemd-sysctl) after every restart.
  echo "$low" > "$knob" || failed=1
  mkdir -p /etc/sysctl.d && echo "net.ipv4.ip_unprivileged_port_start = $low" > /etc/sysctl.d/60-sac-inventory.conf || failed=1
fi
if command -v firewall-cmd >/dev/null 2>&1 && firewall-cmd --state >/dev/null 2>&1; then
  for mode in "" --permanent; do
    firewall-cmd -q $mode --add-port="$http/tcp" --add-port="$https/tcp" --add-port=5353/udp || failed=1
  done
fi
# An install never fails because of this; the app wants to know.
[ -n "$1" ] && exit 0
exit "$failed"
