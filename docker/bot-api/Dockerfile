FROM alpine:3.22 AS builder

RUN apk add --no-cache alpine-sdk linux-headers git zlib-dev openssl-dev gperf cmake

COPY docker/bot-api/version.env /tmp/bot-api-version.env
ARG BOT_API_VERSION
RUN set -eu; \
    expected_version="${BOT_API_VERSION:-}"; \
    . /tmp/bot-api-version.env; \
    if [ -n "$expected_version" ]; then test "$expected_version" = "$BOT_API_VERSION"; fi; \
    git config --global http.version HTTP/1.1; \
    git init /telegram-bot-api; \
    git -C /telegram-bot-api remote add origin https://github.com/tdlib/telegram-bot-api.git; \
    git -C /telegram-bot-api fetch --depth=1 origin "$BOT_API_COMMIT"; \
    git -C /telegram-bot-api checkout --detach FETCH_HEAD; \
    git -C /telegram-bot-api submodule update --init --recursive --depth 1; \
    test "$(git -C /telegram-bot-api/td rev-parse HEAD)" = "$TDLIB_COMMIT"; \
    mkdir /telegram-bot-api/build; \
    cd /telegram-bot-api/build; \
    cmake -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX:PATH=/usr/local ..; \
    cmake --build . --target install --parallel 4; \
    test -x /usr/local/bin/telegram-bot-api; \
    /usr/local/bin/telegram-bot-api --help >/dev/null; \
    rm -rf /telegram-bot-api

FROM alpine:3.22

RUN apk add --no-cache ca-certificates libstdc++ libgcc openssl zlib

COPY --from=builder /usr/local/bin/telegram-bot-api /usr/local/bin/telegram-bot-api

RUN /usr/local/bin/telegram-bot-api --help >/dev/null

CMD ["/usr/local/bin/telegram-bot-api"]
