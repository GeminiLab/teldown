FROM alpine:latest

# Install the toolchain and native libraries required by the official
# telegram-bot-api build. These packages are build-time dependencies; the image
# intentionally stays simple for now so local rebuilds are easy to inspect.
RUN apk update && \
    apk upgrade && \
    apk add alpine-sdk linux-headers git zlib-dev openssl-dev gperf cmake

# Fetch the official Bot API Server source with TDLib submodules.
RUN git config --global http.version HTTP/1.1 && \
    git clone --depth 1 https://github.com/tdlib/telegram-bot-api.git /telegram-bot-api && \
    cd /telegram-bot-api && \
    git submodule update --init --recursive --depth 1 && \
    rm -rf /telegram-bot-api/build && \
    mkdir /telegram-bot-api/build

# Build and install telegram-bot-api into /usr/local/bin.
RUN cd /telegram-bot-api/build && \
    cmake -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX:PATH=/usr/local .. && \
    cmake --build . --target install && \
    cd ../.. && \
    ls -l /usr/local/bin/telegram-bot-api*

# Drop source after installation to keep the runtime layer smaller.
RUN rm -rf /telegram-bot-api

# Fail the image build early if the binary is missing or cannot start.
RUN /usr/local/bin/telegram-bot-api --help

CMD ["/usr/local/bin/telegram-bot-api"]
