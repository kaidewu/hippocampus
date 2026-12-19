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

## 5. LAN only

The server binds `0.0.0.0` inside the container; the restriction is at the publish layer.

- Compose publishes only on `HIPPOCAMPUS_BIND_IP`. Never set it to a public interface.
- Helm defaults to `ClusterIP`. For LAN access use `service.type=LoadBalancer` on a LAN-only
  address pool, or `NodePort`. There is no Ingress template.
- No port forwarding, no tunnels, no mesh VPN.
- Plain HTTP is an accepted risk on the home network. Clients refuse `http://` to non-private hosts.

## 6. Backups

Every device is a full replica of the cloud. Still back up the cloud.

SQLite engine (database and blobs share the data volume). Stop first so the files are consistent:

```sh
docker compose -f deploy/docker-compose.yml stop
docker run --rm -v hippocampus_data:/data -v "$PWD":/backup debian:trixie-slim \
  tar czf /backup/hippocampus-data.tgz -C /data .
docker compose -f deploy/docker-compose.yml start
```

The volume name is prefixed by the compose project; check `docker volume ls`.

PostgreSQL engine. Blobs are never stored in PostgreSQL, so back up both:

```sh
docker compose -f deploy/docker-compose.yml exec -T postgres \
  pg_dump -U hippocampus -d hippocampus --format=custom > hippocampus.dump
# plus the data volume (tar command above) for blobs
```

Restore the dump with `pg_restore`, and the volume by extracting the tarball into an empty volume.

Helm: run the same commands through `kubectl exec`, or use a volume snapshot of the data PVC.

## 7. Recovery

Lost admin password, per engine. The command prints a new password once.

```sh
# Compose, SQLite
docker compose -f deploy/docker-compose.yml run --rm hippocampus admin reset-password --data-dir /data
# Compose, PostgreSQL (profile and database URL come from deploy/.env)
docker compose -f deploy/docker-compose.yml stop hippocampus
docker compose -f deploy/docker-compose.yml run --rm hippocampus admin reset-password --data-dir /data
```

Under Helm, edit the Secret and restart instead (section 4).

## 8. Storage notes

- Do not put the SQLite data volume on NFS; SQLite locking is unreliable there. Use local storage,
  or the PostgreSQL engine.
- The Helm Deployment is `Recreate`, so an upgrade stops the old pod before the new one starts.

## 9. Model license

`multilingual-e5-small` is by its authors, MIT licensed (upstream `intfloat/multilingual-e5-small`).
The ONNX int8 conversion is by Xenova. It is baked into the image.
