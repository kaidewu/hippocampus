# Deploying the Hippocampus cloud

Docker image, Docker Compose and Helm chart for `hippocampus serve --cloud`. Single user, one admin
account, SQLite by default, PostgreSQL optional. All hosts and addresses below are placeholders.

## 1. Build the image

```sh
docker build -f deploy/Dockerfile -t hippocampus:local .
```

The embedding model is baked into the image at `/opt/hippocampus/model`, outside the data volume.

### Pull the published image

Tagged releases publish a multi-arch image (`linux/amd64`, `linux/arm64`) to GHCR:

```sh
docker pull ghcr.io/kaidewu/hippocampus:<version>
HIPPOCAMPUS_IMAGE=ghcr.io/kaidewu/hippocampus:<version> \
  docker compose -f deploy/docker-compose.yml --env-file deploy/.env up -d
```

For Helm, the default `image.repository` is `ghcr.io/kaidewu/hippocampus`; set `image.tag`.

## 2. Compose quickstart

```sh
cp deploy/.env.example deploy/.env      # set HIPPOCAMPUS_BIND_IP to this host's LAN address
docker compose -f deploy/docker-compose.yml --env-file deploy/.env up -d
docker compose -f deploy/docker-compose.yml logs hippocampus   # admin password, printed once
```

`HIPPOCAMPUS_BIND_IP` is mandatory: compose refuses to start without it. Example: `192.168.1.20`.

On each device:

```sh
hippocampus cloud link http://192.168.1.20:7474
```

This is the link while TLS is off, the default. To use HTTPS, see [section 5](#5-https).

## 3. PostgreSQL option

Add the profile block to `deploy/.env`:

```sh
COMPOSE_PROFILES=postgres
HIPPOCAMPUS_PG_PASSWORD=<choose-a-password>
HIPPOCAMPUS_DATABASE_URL=postgres://hippocampus:${HIPPOCAMPUS_PG_PASSWORD}@postgres:5432/hippocampus
```

Or point `HIPPOCAMPUS_DATABASE_URL` at an external PostgreSQL server and leave the profile off.

## 4. Helm

```sh
helm install hippo deploy/helm/hippocampus --set image.repository=<your-registry>/hippocampus --set image.tag=<tag>
kubectl get secret hippo-hippocampus-admin -o jsonpath='{.data.password}' | base64 -d
```

- Get the image to the node: push it to your registry, or import it (`k3s ctr images import`,
  `kind load docker-image`).
- The admin password lives in a generated Secret that `helm upgrade` reuses. Use
  `admin.existingSecret` (key `password`) to bring your own.
- PostgreSQL: `database.existingSecret` names a Secret holding the connection URL under key `url`.
  Unset means SQLite.
- Rotate the password: edit the Secret, then `kubectl rollout restart deployment/hippo-hippocampus`.
  The mounted file wins on every boot; `admin reset-password` is overridden under Helm.
- The Deployment uses `Recreate`: upgrades have a brief downtime.
- HTTPS: the `tls.*` values, off by default ([section 5](#5-https)).

## 5. HTTPS

TLS is off by default. The flags and their rules, `cloud link`, `cloud relink` and the accepted risks
are in the main README, [HTTPS for the cloud](../README.md#https-for-the-cloud). This section covers
the deployment. Examples use a cloud at `192.168.1.20` / `cloud.lan` and a Helm release `hippo`.

### Turn it on

Follow this order:

1. Update every device to v1.4.0 or later ([Upgrading](../README.md#upgrading)).
2. Update the cloud to the same version, still without TLS, including a pinned `image.tag`. An image
   without TLS support rejects `--tls=true` and crash-loops.
3. Stop the service on each device (Ctrl-C on `hippocampus serve`, or
   `hippocampus service uninstall`). A device linked with `http://` sends its token in clear even to
   a cloud that serves TLS.
4. Turn TLS on with the addresses or names people type to reach the cloud: the host's or the
   LoadBalancer's, not the Helm ClusterIP. See below for each method.
5. Read the authority fingerprint in the cloud's log (`tls on ... fingerprint=...`).
6. On each device, run `hippocampus cloud relink https://192.168.1.20:7474`, compare the
   fingerprint, then start the service (`hippocampus serve` or `hippocampus service install`). Check
   with `hippocampus sync status` and `hippocampus doctor`.
7. Change the admin password, which travelled in clear before: Compose and `docker run`,
   [section 8](#8-recovery); Helm, edit the Secret and restart ([section 4](#4-helm)). Devices keep
   their tokens.

A device that is still on `http://` shows the cloud as unreachable and keeps its changes queued.
Nothing is lost; `relink` it.

**Helm.** Keep your settings in a values file and pass it on every `helm upgrade`, together with the
ones you installed with, such as `image.*`:

```yaml
# my-values.yaml
tls:
  enabled: true
  hosts: [192.168.1.20, cloud.lan]
```

```sh
helm upgrade hippo deploy/helm/hippocampus -f my-values.yaml
kubectl rollout status deployment/hippo-hippocampus
kubectl logs deploy/hippo-hippocampus | grep "tls on"
```

The chart fails to render with TLS on and neither `tls.hosts` nor `tls.existingSecret`, with both, or
with `tls.authorityKey` without `tls.existingSecret`. Port, Service and probes do not change.

The old pod is stopped before the new one starts. If the new one does not come up:
`kubectl describe pod -l app.kubernetes.io/instance=hippo` for a pod stuck in `ContainerCreating`
(missing Secret or key; there are no logs), `kubectl logs deploy/hippo-hippocampus` for
`CrashLoopBackOff` (bad hosts or certificate files), `helm rollback hippo` to go back.

**Compose.** Add to `deploy/.env`:

```sh
HIPPOCAMPUS_TLS=true
HIPPOCAMPUS_TLS_HOSTS=192.168.1.20,cloud.lan   # include HIPPOCAMPUS_BIND_IP
```

```sh
docker compose -f deploy/docker-compose.yml up -d        # restart keeps the old variables
docker compose -f deploy/docker-compose.yml logs hippocampus | grep "tls on"
```

**Image alone.** Use a named volume: it holds the authority, and it must be the same one every time
the container is created. If you already run a container, check which volume it has on `/data`
(`docker inspect`) and reuse it, then remove the container (`docker rm -f hippocampus`). Keep the
options you created it with, `HIPPOCAMPUS_DATABASE_URL` above all: without it the cloud starts on
SQLite.

```sh
docker run -d --name hippocampus --restart unless-stopped -p 192.168.1.20:7474:7474 \
  -e HIPPOCAMPUS_TLS=true -e HIPPOCAMPUS_TLS_HOSTS=192.168.1.20,cloud.lan \
  -v hippocampus_data:/data ghcr.io/kaidewu/hippocampus:<version>
docker logs hippocampus 2>&1 | grep "tls on"
```

### Your own certificate

Use `tls.crt` (the server certificate, then any intermediates), `tls.key` (not encrypted) and, if a
private authority signed it, `ca.crt`. It replaces the hosts: set one or the other. The certificate
must name every address people type. The other rules are in
[Your own certificate](../README.md#your-own-certificate). With a certificate from a public authority,
leave out the authority: the log shows no fingerprint and nothing has to be installed.

Helm:

```sh
kubectl create secret generic hippo-tls \
  --from-file=tls.crt --from-file=tls.key --from-file=ca.crt
```

With a certificate from a public authority there is no `ca.crt`: leave out that `--from-file`.

```yaml
tls:
  enabled: true
  hosts: []
  existingSecret: hippo-tls
  authorityKey: ca.crt   # only with a private authority
```

Compose, in `deploy/.env`. `HIPPOCAMPUS_TLS_DIR` is an absolute directory on the host; the other
three are paths inside the container:

```sh
HIPPOCAMPUS_TLS=true
HIPPOCAMPUS_TLS_DIR=/srv/hippocampus-tls
HIPPOCAMPUS_TLS_CERT=/run/secrets/hippocampus-tls/tls.crt
HIPPOCAMPUS_TLS_KEY=/run/secrets/hippocampus-tls/tls.key
HIPPOCAMPUS_TLS_AUTHORITY=/run/secrets/hippocampus-tls/ca.crt   # only with a private authority
```

Leave `HIPPOCAMPUS_TLS_HOSTS` unset. A directory that does not exist stops the start. The server runs
as uid 10001, so on a Linux host that user must be able to enter the directory and read the files, the
key included (not tested on a Linux host):

```sh
sudo sh -c 'chmod 400 /srv/hippocampus-tls/*'
sudo chown -R 10001 /srv/hippocampus-tls
sudo chmod 500 /srv/hippocampus-tls
```

**Renewing.** The server reads the files only at start. Compose: replace the files, give them the
same owner and mode, then
`docker compose -f deploy/docker-compose.yml restart hippocampus`. Helm: update the Secret (the
command above with `--dry-run=client -o yaml | kubectl apply -f -`), then
`kubectl rollout restart deployment/hippo-hippocampus`. Run that restart after every Secret change,
cert-manager renewals included: the change alone does not restart the pod, so the old certificate is
served until it expires. A certificate from the same authority needs
nothing on the devices. A different authority needs `relink` on each device and new trust.

### Trust the certificate

The web UI works after you accept the browser's warning. To remove the warning, install the authority
on each computer and phone. A certificate from a public authority needs none of this.

On a device that is already linked over HTTPS with that authority:

```sh
hippocampus cloud ca authority.crt
```

It writes the verified authority and prints its fingerprint. Compare it with the cloud's log, then
move the file to the other machine. The command never overwrites a file.

**None of these steps was tried on a real device. In particular, iPhone and Android were not tried,
so it is not known that a phone accepts this certificate chain.** Some iOS 18 users report that an
installed root is missing from the trust list. The steps were checked on 2027-01-01 as follows:

| System | Steps | Checked against |
|---|---|---|
| iPhone | AirDrop the file. Settings > Profile Downloaded > Install, within 8 minutes. Then Settings > General > About > Certificate Trust Settings and turn on full trust. | Apple support articles [102400](https://support.apple.com/102400) and [102390](https://support.apple.com/102390). They do not cover sending a `.crt` with AirDrop. |
| Android | Settings > Security & privacy > More security settings > Encryption & credentials > Install a certificate > CA certificate > Install anyway. Needs a screen lock; names vary by phone. | [Google Pixel help](https://support.google.com/pixelphone/answer/2844832) up to "Install a certificate". "CA certificate" and what follows: third-party pages only. |
| macOS | In Keychain Access, drag the file into the System keychain, double-click it, open Trust and choose "Always Trust". | Apple Keychain Access User Guide (kyca2431, kyca11871). |
| Windows | PowerShell: `Import-Certificate -FilePath authority.crt -CertStoreLocation Cert:\CurrentUser\Root` | Microsoft Learn. |
| Debian, Ubuntu | `sudo cp authority.crt /usr/local/share/ca-certificates/hippocampus.crt`, then `sudo update-ca-certificates` | Ubuntu Server documentation. |
| Fedora, RHEL | `sudo cp authority.crt /etc/pki/ca-trust/source/anchors/`, then `sudo update-ca-trust` | Only a search extract of the RHEL 10 documentation; the page could not be opened. |
| Chrome on Linux | `chrome://certificate-manager`, or `certutil -d sql:$HOME/.local/share/pki/nssdb -A -t "C,," -n hippocampus -i authority.crt` | Chromium `cert_management.md` and Root Store FAQ. |
| Firefox | Windows, macOS and Android: it uses the system store by default. Linux: View Certificates > Authorities > Import. | Only a search extract of Mozilla's article; the page did not load. |

Every generated root is named `Hippocampus root`, so remove the old one before you install a new one.
On iPhone: Settings > General > VPN & Device Management. On Android: User credentials, next to
"Install a certificate". On computers, delete it where you added it. The removal steps were not
checked against documentation.

### Address change

With generated certificates, set the new hosts (Compose: also `HIPPOCAMPUS_BIND_IP`), apply as above,
and `relink` each device with the new address, with its service stopped. Phones and computers that
trust the root need nothing. An own certificate must name the new address.

### Replace the authority

Needed after a leaked key or backup, damaged TLS files or an expired root; see
[Replacing the authority](../README.md#replacing-the-authority). Stop the service on each device, then
delete only `/data/tls` on the cloud:

```sh
# Compose
docker compose -f deploy/docker-compose.yml stop
docker compose -f deploy/docker-compose.yml run --rm --entrypoint rm hippocampus -rf /data/tls
docker compose -f deploy/docker-compose.yml up -d

# docker run
docker stop hippocampus
docker run --rm --entrypoint rm -v hippocampus_data:/data ghcr.io/kaidewu/hippocampus:<version> -rf /data/tls
docker start hippocampus

# Helm: TLS off, delete, TLS on again. Works even when damaged files stop the pod.
helm upgrade hippo deploy/helm/hippocampus -f my-values.yaml --set tls.enabled=false
kubectl rollout status deployment/hippo-hippocampus
kubectl exec deploy/hippo-hippocampus -- rm -rf /data/tls
helm upgrade hippo deploy/helm/hippocampus -f my-values.yaml
```

With Helm the cloud serves HTTP between the two upgrades. Afterwards `relink` each device, comparing
the new fingerprint, remove the old root from every phone and computer, and install the new file.

### Lost data volume

The volume holds the generated authority, so losing it creates a new one on the next start.

- **SQLite:** memory, tokens and authority are gone, and `relink` refuses the empty cloud. Restore the
  volume from a backup ([section 7](#7-backups)).
- **PostgreSQL:** tokens survive, so `relink` each device and trust the new file. Blobs were in the
  volume: restore it from a backup if you can.

Restore the files with owner `10001:10001`. The server narrows the modes under `/data/tls` at start,
which it cannot do on files owned by root, so the start fails.

With your own certificate the files live outside the volume, so phones and computers need nothing new.

### Back to HTTP

1. Stop the service on each device.
2. Turn TLS off: Helm, `tls.enabled: false` and `helm upgrade`; Compose, set `HIPPOCAMPUS_TLS=false`
   in `deploy/.env` and `up -d` (removing the line while hosts or files are still set stops the
   start); `docker run`, create the container again without the TLS variables, same volume.
3. On each device, `hippocampus cloud relink http://192.168.1.20:7474`, then start the service.

v1.3.0 cannot read a device configuration that stores an authority, so `relink` to `http://` before
you downgrade a device. This is not a promise that a downgrade works: v1.4.0 also has a database
migration.

## 6. LAN only

The server binds `0.0.0.0` inside the container; the restriction is at the publish layer.

- Compose publishes only on `HIPPOCAMPUS_BIND_IP`. Never set it to a public interface.
- Helm defaults to `ClusterIP`. For LAN access use `service.type=LoadBalancer` on a LAN-only
  address pool, or `NodePort`. There is no Ingress template.
- No port forwarding, no tunnels, no mesh VPN.
- Plain HTTP, the default, is an accepted risk on the home network; [HTTPS](#5-https) is optional. Clients refuse `http://` to non-private hosts.

## 7. Backups

Every device is a full replica of the cloud. Still back up the cloud.

With TLS on, the data volume also holds private keys in `/data/tls`: back it up with the data, and
keep the copy private. The commands below create files only their owner can read (a Compose volume
archive belongs to root). An own certificate and key are not in the volume: back them up separately.

SQLite engine (database and blobs share the data volume). Stop first so the files are consistent:

```sh
docker compose -f deploy/docker-compose.yml stop
docker run --rm -v hippocampus_data:/data -v "$PWD":/backup debian:trixie-slim \
  sh -c 'umask 077; tar czf /backup/hippocampus-data.tgz -C /data .'
docker compose -f deploy/docker-compose.yml start
```

The volume name is prefixed by the compose project; check `docker volume ls`.

PostgreSQL engine. Blobs are never stored in PostgreSQL, so back up both:

```sh
(umask 077; docker compose -f deploy/docker-compose.yml exec -T postgres \
  pg_dump -U hippocampus -d hippocampus --format=custom > hippocampus.dump)
# plus the data volume (tar command above) for blobs
```

Restore the dump with `pg_restore`, and the volume by extracting the tarball into an empty volume.

Helm: for a consistent SQLite copy, stop the cloud with
`kubectl scale deployment/hippo-hippocampus --replicas=0`, take a volume snapshot of the data PVC,
then scale back to 1. With PostgreSQL, dump the database with `pg_dump` and snapshot the PVC for the
blobs.

## 8. Recovery

Lost admin password. The command prints a new password once and needs the cloud stopped.

```sh
# Compose (profile and database URL come from deploy/.env)
docker compose -f deploy/docker-compose.yml stop hippocampus
docker compose -f deploy/docker-compose.yml run --rm hippocampus admin reset-password --data-dir /data
docker compose -f deploy/docker-compose.yml start hippocampus

# docker run (PostgreSQL: pass the same -e HIPPOCAMPUS_DATABASE_URL to the second command)
docker stop hippocampus
docker run --rm -v hippocampus_data:/data ghcr.io/kaidewu/hippocampus:<version> admin reset-password --data-dir /data
docker start hippocampus
```

Under Helm, edit the Secret and restart instead (section 4).

## 9. Storage notes

- Do not put the SQLite data volume on NFS; SQLite locking is unreliable there. Use local storage,
  or the PostgreSQL engine.
- The Helm Deployment is `Recreate`, so an upgrade stops the old pod before the new one starts.

## 10. Model license

`multilingual-e5-small` is by its authors, MIT licensed (upstream `intfloat/multilingual-e5-small`).
The ONNX int8 conversion is by Xenova. It is baked into the image.
