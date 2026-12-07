# Luhave share server

Makes the links of **Share link** in Luhave: people open the link and watch the clip in their browser, without
downloading anything. It runs on Cloudflare (Workers, R2 storage, D1 database), in the account of whoever publishes
Luhave.

- Luhave uploads a 720p, 60 fps copy (at most 50 MB, about 2:20 minutes). The clip itself stays on the computer.
- Clips are deleted after 14 days: by the server once a day, and by Cloudflare's own rule after 15 days as a backup.
- Links have 10 random letters and numbers (about 8 × 10¹⁷ possibilities), so they cannot be guessed. The page is
  hidden from search engines.
- At most 20 uploads per person (IP address) in 24 hours, 1,000 uploads for everyone together in 24 hours, and 10 GB
  for all clips together. When a limit is reached, new uploads wait (Luhave says so) until the next day or until old
  clips are deleted. These are exactly Cloudflare's free amounts, so uploads can never cost money.
- The page has a **Report** button. After 3 reports from different people the clip is hidden until you look at it.
- IP addresses are stored only scrambled with a secret (`IP_SALT`), for the upload limit and to count each person's
  report once.
- Only the person who shared a clip (Luhave keeps their delete key) or you (admin token) can delete it early.

The limits are in `wrangler.jsonc` (`vars`). `MAX_CLIP_MB` and `KEEP_DAYS` must match `app/src/share.rs`.

## Put it online (once)

You need a free Cloudflare account (cloudflare.com). Cloudflare may ask to turn on R2 and to add a card, even though
this stays within the free part for a small group (see the costs below).

```powershell
cd E:\Luhave\share
npm install
node setup.mjs
```

`setup.mjs` signs in to Cloudflare in your browser (the first time), creates the storage and the database, puts the
server online and makes its secrets. The first time Cloudflare may ask for a name for your `workers.dev` address. At
the end it prints the address, such as `https://luhave-share.yourname.workers.dev`. That address goes into
`LUHAVE_SHARE_URL` in `.cargo/config.toml`, and Luhave builds from then on have the Share button.

The admin token is saved only on your computer, in `.luhave\share-admin.json` in your user folder. Running
`setup.mjs` again updates the server and keeps the token.

## Look after it

```powershell
node admin.mjs list                  # reported and hidden clips, and how much is stored
node admin.mjs delete <link>         # take any clip offline now
node admin.mjs restore <link>        # show a hidden clip again after checking it
```

If someone asks you to remove a clip (for example their own video, or something illegal), delete it with
`admin.mjs delete`. A budget alert in the Cloudflare dashboard (Billing) tells you if anything ever costs money.

## Costs (Cloudflare prices checked on 2026-12-07)

- Storage: the first 10 GB are free, then $0.015 per GB per month. Watching is free (no charge for traffic).
- 1 million uploads and 10 million views a month are free; the server's program runs 100,000 times a day for free.
- With the limits above (10 GB, 1,000 uploads a day = about 30,000 a month) storage and uploads always stay free.
- The server's program runs on Workers' free plan, which stops for the day instead of charging.
- Views are not limited by the server. Each view reads the video a few times; going over the free 10 million reads a
  month would take roughly 100,000 views every day. If that ever happens, the budget alert tells you.

## Test it on this computer

```powershell
npm test
```

Starts a local copy of Cloudflare (no account needed) and checks uploading, playing in parts, the size and upload
limits, reports, deleting and the 14-day cleanup. To try Luhave against it, run `npx wrangler dev` here (after
`npx wrangler d1 execute luhave-share --local --file schema.sql`) and start Luhave with
`LUHAVE_SHARE_URL=http://127.0.0.1:8787`.
