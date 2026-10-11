# Storage Layer — Deployment

---

## Cloudflare R2 setup

### 1. Create R2 bucket

1. Log in to [Cloudflare Dashboard](https://dash.cloudflare.com)
2. Navigate to **R2 Object Storage**
3. Click **Create bucket**
4. Name: `clippingtool-media` (or your chosen name — set as `R2_BUCKET_NAME`)
5. Region: **Automatic** (Cloudflare distributes globally)

### 2. Create R2 API token

1. In R2 settings, go to **Manage R2 API Tokens**
2. Click **Create API Token**
3. Permissions: **Object Read & Write**
4. Scope: **Specific bucket** → `clippingtool-media`
5. Copy **Access Key ID** → `R2_ACCESS_KEY_ID`
6. Copy **Secret Access Key** → `R2_SECRET_ACCESS_KEY`
7. Copy **Account ID** from dashboard → `R2_ACCOUNT_ID`

Store these in your secrets manager. Never commit to version control.

### 3. Set CORS policy on the bucket

The browser uploads directly to R2 using presigned PUT URLs.
CORS must allow PUT from your frontend domain:

```json
[
  {
    "AllowedOrigins": ["https://app.clippingtool.com"],
    "AllowedMethods": ["PUT", "GET"],
    "AllowedHeaders": ["*"],
    "ExposeHeaders": ["ETag"],
    "MaxAgeSeconds": 3600
  }
]
```

Apply via Cloudflare Dashboard or API:
```bash
curl -X PUT "https://api.cloudflare.com/client/v4/accounts/<account-id>/r2/buckets/<bucket>/cors" \
  -H "Authorization: Bearer <cloudflare-api-token>" \
  -H "Content-Type: application/json" \
  -d '{"rules":[{"allowed_origins":["https://app.clippingtool.com"],"allowed_methods":["PUT","GET"],"allowed_headers":["*"],"max_age_seconds":3600}]}'
```

### 4. Optional: enable CDN delivery

For public clip delivery without egress fees:

1. In R2 bucket settings, click **Connect Domain**
2. Set up `cdn.clippingtool.com` as a custom domain
3. Cloudflare automatically caches R2 objects at edge

Update the API config to return CDN URLs for public objects.

### 5. Optional: enable lifecycle rules

To auto-delete old recordings after a configurable period:

```json
{
  "Rules": [
    {
      "ID": "delete-archived-recordings",
      "Filter": { "Prefix": "org/" },
      "Status": "Enabled",
      "Expiration": { "Days": 90 }
    }
  ]
}
```

**Warning:** Only enable this if you are certain you no longer need the objects.
The primary retention mechanism is the application-layer archiver job, which
tracks deletion in `recording_segments.status`. The lifecycle rule is a
last-resort safety net.

---

## NVMe setup on media nodes

The NVMe configuration is part of media node setup — see
[../media-node/DEPLOYMENT.md](../media-node/DEPLOYMENT.md).

Summary:
```bash
# Format and mount NVMe
sudo mkfs.ext4 -L nvme-media /dev/nvme0n1
sudo mkdir -p /mnt/nvme
sudo mount /dev/nvme0n1 /mnt/nvme

# Create recording directories
sudo mkdir -p /mnt/nvme/recordings
sudo chown -R mediamtx:mediamtx /mnt/nvme

# Add to /etc/fstab for persistence
echo "LABEL=nvme-media  /mnt/nvme  ext4  defaults,noatime  0 0" | sudo tee -a /etc/fstab
```

---

## Verifying R2 access

```bash
# Test from the API server (using aws-cli or rclone)
AWS_ACCESS_KEY_ID=$R2_ACCESS_KEY_ID \
AWS_SECRET_ACCESS_KEY=$R2_SECRET_ACCESS_KEY \
aws s3 ls s3://clippingtool-media/ \
  --endpoint-url https://<account-id>.r2.cloudflarestorage.com

# Test presigned URL generation (from the running API)
curl -X POST https://api.clippingtool.com/v1/assets/upload-url \
  -H "Authorization: Bearer <user-jwt>" \
  -H "Content-Type: application/json" \
  -d '{"filename":"test.mp4","content_type":"video/mp4","size_bytes":1024}'
```
