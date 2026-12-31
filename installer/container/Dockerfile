# Image de Rusty Home, faite avec les archives de installer/package.sh :
#   docker build -f installer/container/Dockerfile -t rusty-home target/paquet
FROM --platform=$BUILDPLATFORM alpine:3.23 AS package
ARG TARGETARCH
COPY rusty-home-linux-*.tar.gz /
RUN case $TARGETARCH in amd64) machine=x64 ;; *) machine=$TARGETARCH ;; esac \
    && tar -xzf "/rusty-home-linux-$machine.tar.gz" \
    && mkdir /app /data \
    && mv /rusty-home/rusty-home /rusty-home/ui /rusty-home/extensions /rusty-home/VERSION /rusty-home/LICENSE-* /rusty-home/NOTICES.txt /app/

FROM alpine:3.23
COPY --from=package /app /app
COPY --from=package --chown=1000:1000 --chmod=700 /data /data
# Un journal sans couleurs se lit partout.
ENV NO_COLOR=1
USER 1000:1000
WORKDIR /data
VOLUME /data
EXPOSE 8420
# La connexion est chiffrée, sauf pour la maison simulée.
HEALTHCHECK --start-period=60s --start-interval=2s CMD \
    wget -q -T 5 --no-check-certificate -O /dev/null https://127.0.0.1:8420/api/v1/session \
    || wget -q -T 5 -O /dev/null http://127.0.0.1:8420/api/v1/session
ENTRYPOINT ["/app/rusty-home", "--address", "0.0.0.0:8420", "--interface", "/app/ui", \
    "--extensions", "/app/extensions", "--data", "/data/rusty-home.db", "--backups", "/data/backups"]
