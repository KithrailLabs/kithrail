#!/bin/sh
set -eu
umask 077
test "$(id -u)" = 1000
export PATH=/bin:/sbin:/usr/bin HOME=/work/.home USER=worker
export FONTCONFIG_FILE=/etc/fonts/fonts.conf LANG=C
export KITHRAIL_HOME=$HOME/node KITHRAIL_KEY_FILE=$HOME/key
export DISPLAY=:7 GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1
export XDG_DATA_DIRS=/usr/share XDG_RUNTIME_DIR=$HOME/tmp GSETTINGS_BACKEND=memory
export GSETTINGS_SCHEMA_DIR=$HOME/schemas
# The root image contains data files only. Recreate the user-visible
# caches a graphical distribution normally builds during installation.
export GDK_PIXBUF_MODULE_FILE=$HOME/loaders.cache
/usr/lib/x86_64-linux-gnu/gdk-pixbuf-2.0/gdk-pixbuf-query-loaders > "$GDK_PIXBUF_MODULE_FILE"
export XDG_DATA_HOME=$HOME/.local/share
mkdir -p "$GSETTINGS_SCHEMA_DIR" "$XDG_DATA_HOME/mime"
ln -s /usr/share/mime/packages "$XDG_DATA_HOME/mime/packages"
update-mime-database "$XDG_DATA_HOME/mime"
glib-compile-schemas --targetdir "$GSETTINGS_SCHEMA_DIR" /usr/share/glib-2.0/schemas
echo 'Starting isolated Linux graphical session'
Xvfb :7 -screen 0 1440x960x24 -nolisten tcp -noreset &
x=$!
for i in $(seq 1 100); do
    [ -S /tmp/.X11-unix/X7 ] && break
    kill -0 "$x"
    sleep 0.1
done
test -S /tmp/.X11-unix/X7
echo 'Checking the Linux dashboard with real Tauri, GTK and WebKit'
if [ -e /test-no-indicator ]; then
    dbus-run-session -- kithrail-desktop --verify-desktop 2>"$HOME/desktop.log" || { cat "$HOME/desktop.log"; exit 1; }
    grep 'System tray unavailable' "$HOME/desktop.log"
else
    dbus-run-session -- kithrail-desktop --verify-desktop
fi
test -S "$KITHRAIL_HOME/control.sock"
kithraild status >"$HOME/overview"
grep -q '"network": false' "$HOME/overview"
kithraild shutdown >/dev/null
kill "$x"
echo 'Linux desktop connected and left its daemon running'
