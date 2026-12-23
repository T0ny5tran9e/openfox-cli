FROM node:22-bookworm-slim

# Pinned OpenCode release under test. Override for the v1 baseline:
#   docker build --build-arg OPENCODE_VERSION=1.19.6 -t openfox-opencode-v1:1.19.6 .
ARG OPENCODE_VERSION=2.4.4
ENV OPENCODE_VERSION=${OPENCODE_VERSION}

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      bash ca-certificates curl jq coreutils \
 && rm -rf /var/lib/apt/lists/*

# Pin the exact release; fail the build if another version lands.
# The same installer serves v1 packages (it detects 1.x versions).
RUN curl -fsSL https://opencode.ai/v2/install -o /tmp/install.sh \
 && bash /tmp/install.sh --version "${OPENCODE_VERSION}" --no-modify-path \
 && rm /tmp/install.sh \
 && { v="$(/root/.opencode/bin/opencode --version | tr -d '\r' | awk '{print $NF}' | sed 's/^v//')"; echo "ACTUAL_VERSION=[$v] EXPECTED=[${OPENCODE_VERSION}]"; test "$v" = "${OPENCODE_VERSION}"; } \
 && /root/.opencode/bin/opencode --version

ENV PATH="/root/.opencode/bin:${PATH}"
WORKDIR /workspace

COPY smoke.sh /usr/local/bin/smoke
COPY readonly-permissions.json /opt/permissions.json
COPY opencode-standalone-shim.sh /opt/shim/opencode
RUN chmod +x /usr/local/bin/smoke /opt/shim/opencode

ENTRYPOINT ["/usr/local/bin/smoke"]
