# syntax=docker/dockerfile:1
# Image of the directory: Debian's own slapd package and three files of this folder, nothing
# from a third party. Build context: this folder.

FROM debian:trixie-slim
# The commit being built: a new release never reuses an older layer, and gets the packages
# Debian publishes that day.
ARG BUILD_REVISION=
# The user's numbers are fixed: they own the files of the existing ldap-data volumes.
# no_configuration: the package must not create a directory of its own.
RUN echo "building ${BUILD_REVISION:-a local copy}" \
    && groupadd --system --gid 101 openldap \
    && useradd --system --uid 100 --gid 101 --home-dir /var/lib/ldap --no-create-home --shell /usr/sbin/nologin openldap \
    && echo 'slapd slapd/no_configuration boolean true' | debconf-set-selections \
    && apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get upgrade -y \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends slapd ldap-utils \
    && rm -rf /var/lib/apt/lists/*
COPY config.ldif tree.ldif /usr/local/share/teamtak/
COPY --chmod=755 entrypoint.sh /usr/local/bin/teamtak-directory
EXPOSE 389
# The packages keep their own licenses (/usr/share/doc); OpenLDAP's is the OLDAP-2.8.
LABEL org.opencontainers.image.licenses="AGPL-3.0-only AND OLDAP-2.8" \
      org.opencontainers.image.source="https://github.com/Titou74/TeamTAK"
ENTRYPOINT ["/usr/local/bin/teamtak-directory"]
CMD ["serve"]
