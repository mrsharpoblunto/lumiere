#!/bin/bash
if [ "$(whoami)" != "root" ]; then
	echo "Sorry, you are not root. Re-run this script using sudo"
	exit 1
fi

PI_USER="${SUDO_USER:-pi}"
PI_HOME=$(eval echo "~$PI_USER")

# install dependencies (no Node.js required on the Pi)
apt-get install -y build-essential openssl curl mpg123

# install Rust toolchain
if [ ! -x "$PI_HOME/.cargo/bin/cargo" ]; then
  su - "$PI_USER" -c 'curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal'
fi

# build the single native Rust binary (web server + HomeKit + audio + LED matrix renderer)
su - "$PI_USER" -c "export PATH=\"$PI_HOME/.cargo/bin:\$PATH\" && cd \"$(pwd)\" && cargo build --release -p pixelheart"

# generate self signed ssl certs
ip address show | grep -Po '(?<=inet )\d*.\d*.\d*.\d*.(?=/)' | while read -r line
do
    if [[ $line != '127.0.0.1' ]]; then
        echo $line
        mkdir -p ssl
        openssl req -x509 -nodes -days 3650 -newkey rsa:2048 -subj "/C=US/CN=$line" -keyout ssl/server.key -out ssl/server.crt
        break
    fi
done
chmod +r ssl/server.key

# set the app-server to auto start on boot
cp scripts/systemd.conf /etc/systemd/system/pixelheart.service
cwd=$(pwd)
sed -i.bak 's|CWD|'"$cwd"'|g' /etc/systemd/system/pixelheart.service
rm /etc/systemd/system/pixelheart.service.bak
systemctl enable pixelheart

# add cron job to check for updates every 15 minutes
cron_job="*/15 * * * * cd $cwd && ./scripts/update.sh >> /var/log/pixelheart-update.log 2>&1"
(crontab -l 2>/dev/null | grep -v -E "lumiere|pixelheart"; echo "$cron_job") | crontab -
