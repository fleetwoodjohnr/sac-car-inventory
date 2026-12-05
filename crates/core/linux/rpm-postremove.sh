# Undo allow-phones.sh when the app is uninstalled ($1 is 0), not when it's updated.
[ "$1" = 0 ] || exit 0
# Close copies still running (in the tray), so the next install starts instead of handing over
# to them, and forget the install id, so it starts fresh.
pkill -x sac-inventory 2>/dev/null
rm -rf /var/lib/com.surrattauto.inventory
if [ -f /etc/sysctl.d/60-sac-inventory.conf ]; then
  rm -f /etc/sysctl.d/60-sac-inventory.conf
  # Back to the kernel default, then whatever other settings files ask for.
  echo 1024 > /proc/sys/net/ipv4/ip_unprivileged_port_start 2>/dev/null
  command -v sysctl >/dev/null 2>&1 && sysctl -q --system >/dev/null 2>&1
fi
if command -v firewall-cmd >/dev/null 2>&1 && firewall-cmd --state >/dev/null 2>&1; then
  for mode in "" --permanent; do
    firewall-cmd -q $mode --remove-port=80/tcp --remove-port=443/tcp --remove-port=5353/udp >/dev/null 2>&1
  done
fi
exit 0
