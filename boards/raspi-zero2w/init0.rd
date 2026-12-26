@export TZ=CST-8
@/bin/ipcserv /drivers/logd /dev/log

# Bring up HDMI Mailbox framebuffer + boot splash FIRST (matches upstream raspix)
# so the GPU rainbow screen clears immediately and every driver step is visible on HDMI.
@/bin/ipcserv /drivers/displaymand
@/bin/ipcserv /drivers/raspix/fbdisplayd /dev/disp0
@/bin/ipcserv /drivers/fontd -l -h

@/bin/ipcserv /sbin/splashd -w 400 -h 260 -f 14 -d
@/bin/splash -i /usr/system/images/logos/ewokos.png -m "EwokOS Zero 2 W booting..." -p 5

# Serial console (115200 8N1 on GPIO14/15 TXD/RXD) + CPU telemetry + 1 GHz boost
@/bin/splash -m "start /dev/tty0 & /dev/cpu" -p 12
@/bin/ipcserv /drivers/raspix/uartd /dev/tty0
@/bin/ipcserv /drivers/raspix/cpud /dev/cpu
@/sbin/cpuboost
@/bin/ipcserv /sbin/sessiond
@/bin/bgrun /bin/session -r -t /dev/tty0

# Core system services
@/bin/splash -m "start core services" -p 25
@/bin/ipcserv /drivers/timerd
@/bin/ipcserv /drivers/timed /dev/time
@/bin/ipcserv /drivers/nulld /dev/null
@/bin/ipcserv /drivers/piped /dev/pipe0
@/bin/ipcserv /drivers/ramfsd /tmp

# Headless boot diagnostic logger (writes /boot_diag.txt snapshots to rootfs)
@/bin/bgrun /sbin/deskhold --boot-diag

# On-board CYW43436 SDIO Wi-Fi (/dev/wl0) + lwIP network stack (/dev/net0) + Telnet/SSH
# Bring up networking BEFORE USB/audio/desktop so headless SSH/Telnet works immediately.
# Configure Wi-Fi credentials in /etc/wlan/network.json or via Settings.
@/bin/splash -m "start Wi-Fi (/dev/wl0)" -p 42
@/bin/ipcserv /drivers/raspix/wland /dev/wl0
@/bin/splash -m "start network (/dev/net0)" -p 56
@/bin/ipcserv /drivers/netd /dev/net0 /dev/wl0
@/bin/bgrun /sbin/telnetd
@/bin/bgrun /sbin/sshd

# DWC2 USB OTG host + HID input stack (keyboard, mouse, touchscreen)
@/bin/splash -m "start USB HID (usbhostd)" -p 68
@/bin/ipcserv /drivers/raspix/usbhostd /dev/hid0
@/bin/ipcserv /drivers/raspix/hid_keybd /dev/keyb0 /dev/hid0
@/bin/ipcserv /drivers/vkeybd /dev/vkeyb
@/bin/ipcserv /drivers/raspix/hid_moused /dev/mouse0 /dev/hid0
@/bin/ipcserv /drivers/raspix/hid_touchd /dev/touch0 /dev/hid0

# On-board Bluetooth HCI (/dev/bt0) + Bluetooth HID keyboard/mouse bridges
@/bin/splash -m "start Bluetooth (/dev/bt0)" -p 78
@/bin/ipcserv /drivers/raspix/btd /dev/bt0
@/bin/ipcserv /drivers/raspix/hid_keybd /dev/keyb1 /dev/bt0 bt
@/bin/ipcserv /drivers/raspix/hid_moused /dev/mouse1 /dev/bt0 bt

# VC4 HDMI audio (/dev/sound0) + EwokOS multi-stream audio mixer (/dev/audio)
@/bin/splash -m "start HDMI audio (/dev/sound0)" -p 86
@/bin/ipcserv /drivers/raspix/hdmi_soundd /dev/sound0
@/bin/ipcserv /drivers/audiod /dev/audio

# Close splashd (-p 100 exits splashd cleanly) before starting Desk Protocol compositor
@/bin/splash -m "start EwokOS Desktop" -p 100
@/bin/ipcserv /drivers/deskd /dev/desk
@/bin/ipcserv /drivers/xdeskd /dev/x
@/bin/bgrun /sbin/deskvncd

# Zygote-based per-app isolated NSH desktop runtime (keeps init from falling back to /etc/init.rd)
@/sbin/deskhold
