#!/bin/bash
if [ "$(whoami)" != "root" ]; then
	echo "Sorry, you are not root. Re-run this script using sudo"
	exit 1
fi

PI_USER="${SUDO_USER:-pi}"
PI_HOME=$(eval echo "~$PI_USER")

# install dependencies
apt-get install -y build-essential openssl libavahi-compat-libdnssd-dev curl unzip mpg123

# install Rust toolchain (for native Pi renderer + WASM client build)
if [ ! -x "$PI_HOME/.cargo/bin/cargo" ]; then
  su - "$PI_USER" -c 'curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal'
fi
export PATH="$PI_HOME/.cargo/bin:$PATH"
su - "$PI_USER" -c "$PI_HOME/.cargo/bin/rustup target add wasm32-unknown-unknown"
if ! command -v wasm-pack >/dev/null 2>&1; then
  su - "$PI_USER" -c 'curl https://rustwasm.github.io/wasm-pack/installer/init.sh -sSf | sh'
fi

# install fnm
curl -fsSL https://fnm.vercel.app/install | bash
FNM_PATH="$PI_HOME/.local/share/fnm"
if [ -d "$FNM_PATH" ]; then
  export PATH="$FNM_PATH:$PATH"
  eval "`fnm env`"
fi

# install node & set caps
fnm i v24.0.2
setcap 'cap_sys_nice=eip' $(which node)
setcap 'cap_net_bind_service=+ep' $(which node)

# build the native Rust renderer, web client (WASM), and node deps
npm install
npm run build:renderer
npm run build:client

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
cp scripts/systemd.conf /etc/systemd/system/lumiere.service
cwd=$(pwd)
sed -i.bak 's|CWD|'"$cwd"'|g' /etc/systemd/system/lumiere.service
rm /etc/systemd/system/lumiere.service.bak
systemctl enable lumiere

# add cron job to check for updates every 15 minutes
cron_job="*/15 * * * * cd $cwd && ./scripts/update.sh >> /var/log/lumiere-update.log 2>&1"
(crontab -l 2>/dev/null | grep -v "lumiere"; echo "$cron_job") | crontab -
