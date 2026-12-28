#!/usr/bin/env python3
"""Gives each EasyCube server a name.{mc,gg,ez,ec}.{cube.yt,paw.lat} pointing at whoever asked. No accounts."""
import hashlib, ipaddress, json, os, re, secrets, sqlite3, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

WORDS = """acorn alder amber anchor apple apricot arch aspen atlas autumn badger bamboo barley basil bay beach
beacon bear beaver berry birch bison blossom bluff boulder branch breeze brick bridge brook bubble bunny cabin
cactus camel candle canoe canyon carrot castle cedar cello cherry chestnut cliff clover cloud cobalt cocoa comet
compass copper coral cosmos cotton coyote crane crater creek cricket crimson crow crystal cub cypress daisy dawn
deer delta desert dew dolphin dove dragon drift drum dune eagle earth echo eel elder elk elm ember emerald falcon
fawn feather fern fiddle fig finch fir fjord flame flint flower fog forest fossil fox frog frost galaxy garden
garnet gecko geyser ginger glacier glade globe goat gold goose granite grape grass grove gull harbor hare harp
harvest hawk hazel heath hedge heron hill holly honey horizon horse iceberg igloo indigo iris iron island ivory
ivy jade jaguar jasmine jelly jewel juniper kayak kelp kettle kite kiwi koala lagoon lake lantern larch lark
laurel lava leaf lemon leopard lichen light lilac lily lime linen lion lizard llama lobster lotus lynx magnet
magpie mango maple marble marsh meadow melody melon meteor mint mist mole moon moose moss mountain mouse mug
nectar nest nickel night noodle north nutmeg oak oasis ocean olive onyx opal orange orbit orchard orchid otter
owl oyster paddle palm panda panther paper parrot peach peak pear pearl pebble pelican penguin pepper petal
phoenix piano pine planet plum pocket polar pond poplar poppy portal prairie puffin pumpkin quail quartz quill
rabbit raccoon rain rainbow raven reed reef ridge river robin rocket rose ruby rust saddle saffron sage sail
salmon sand sapphire satin seal season seed shadow shell shore silk silver sky slate snow sparrow spice spring
spruce squirrel star steam stone stork storm stream summer summit sun swan swift tea teal temple thistle thunder
tiger timber toast topaz torch tower trail tree trout tulip tundra turtle twig valley velvet violet violin
volcano waffle wagon walnut walrus water wave whale wheat whisper willow wind window winter wolf wood wren
yarn yew zebra zephyr zinc""".split()
SUFFIXES = [f'{sub}.{zone}' for zone in ('cube.yt', 'paw.lat') for sub in ('mc', 'gg', 'ez', 'ec')]
ID = re.compile(r'[0-9a-f]{32}')
NAME = re.compile(r'[a-z0-9](?:[a-z0-9-]{1,30}[a-z0-9])')
# Names that would look official or impersonate a brand.
RESERVED = set('''www admin api panel mail smtp imap pop ns ns1 ns2 dns status abuse help support wpad isatap localhost
mx webmail email ftp ssh vpn proxy cdn static assets postmaster webmaster security secure login signin signup auth
account accounts verify billing pay payment cube cubeyt easycube anta antacloud paypal apple icloud google gmail
microsoft outlook hotmail amazon netflix facebook instagram whatsapp telegram discord steam steamcommunity roblox
epicgames binance coinbase metamask ledger trezor proton ovh mojang minecraft'''.split())
MAX_PER_IP, MAX_TOTAL = 2, 5000
# A name belongs to whoever is online with it: the app checks in every minute.
ONLINE, KEEP = 180, 86400


class AntaCloud:
    def __init__(self, key):
        self.key = key

    def call(self, zone, method, path='', body=None):
        req = urllib.request.Request(
            f'https://cloud.antaxium.com/api/v1/dns/zones/{zone}/entries{path}', method=method,
            data=None if body is None else json.dumps(body).encode(),
            headers={'authorization': 'Bearer ' + self.key, 'content-type': 'application/json',
                     'user-agent': 'easycube-dns'})
        with urllib.request.urlopen(req, timeout=12) as res:
            return None if res.status == 204 else json.load(res)['data']

    def rows(self, fqdn):
        sub, zone = split(fqdn)
        names = {fqdn, f'_minecraft._tcp.{fqdn}'}
        return zone, [r for r in self.call(zone, 'GET') if r['fqdn'].rstrip('.').lower() in names]

    def used(self, fqdn):
        return bool(self.rows(fqdn)[1])

    def put(self, fqdn, ip, port):
        """Replace the two records of one address."""
        self.drop(fqdn)
        sub, zone = split(fqdn)
        self.call(zone, 'POST', body={'name': sub, 'type': 'A', 'value': ip, 'ttl': 60, 'priority': None})
        self.call(zone, 'POST', body={'name': f'_minecraft._tcp.{sub}', 'type': 'SRV',
                                      'value': f'0 {port} {fqdn}', 'ttl': 60, 'priority': 0})

    def drop(self, fqdn):
        zone, rows = self.rows(fqdn)
        for row in rows:
            self.call(zone, 'DELETE', f"/{row['id']}")


def split(fqdn):
    """'a.mc.cube.yt' -> ('a.mc', 'cube.yt')"""
    parts = fqdn.split('.')
    return '.'.join(parts[:2]), '.'.join(parts[2:])


class Refused(Exception):
    def __init__(self, status, reason):
        self.status, self.reason = status, reason


class Book:
    # shortcut: one global lock and one DNS call at a time, shard it if claims ever queue up.
    def __init__(self, path, dns):
        self.dns, self.lock = dns, threading.Lock()
        self.db = sqlite3.connect(path, check_same_thread=False, isolation_level=None)
        self.db.execute('CREATE TABLE IF NOT EXISTS names(fqdn TEXT PRIMARY KEY, token TEXT UNIQUE,'
                        ' ip TEXT, port INTEGER, seen REAL)')
        # Public counters. A running server is a random id and its player count.
        self.db.execute('CREATE TABLE IF NOT EXISTS running(id TEXT PRIMARY KEY, ip TEXT, players INTEGER, seen REAL)')
        self.db.execute('CREATE TABLE IF NOT EXISTS totals(seconds REAL)')
        self.db.execute('INSERT INTO totals SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM totals)')

    def claim(self, ip, port, token, name='', suffix=SUFFIXES[0]):
        """name '' means: keep the current one, or pick two random words."""
        try:
            public = ipaddress.IPv4Address(ip).is_global
        except ValueError:
            public = False
        if not public:
            raise Refused(400, 'ipv4_required')
        if type(port) is not int or not 1024 <= port <= 65535:
            raise Refused(400, 'bad_port')
        if suffix not in SUFFIXES or type(name) is not str:
            raise Refused(400, 'bad_name')
        if name and (not NAME.fullmatch(name) or '--' in name or name in RESERVED):
            raise Refused(400, 'bad_name')
        with self.lock:
            self.expire()
            row = token and self.db.execute('SELECT fqdn, ip, port FROM names WHERE token=?',
                                            (digest(token),)).fetchone()
            old = row[0] if row else None
            since = time.time() - ONLINE
            count = lambda where, *a: self.db.execute('SELECT COUNT(*) FROM names' + where, a).fetchone()[0]
            # Also checked when coming back online, so sleeping names cannot be piled up.
            others = count(' WHERE ip=? AND seen>=? AND token!=?', ip, since, digest(token)) if token else \
                count(' WHERE ip=? AND seen>=?', ip, since)
            if others >= MAX_PER_IP:
                raise Refused(429, 'too_many')
            wanted = f'{name}.{suffix}' if name else old if old and old.endswith('.' + suffix) else None
            if old and wanted == old:
                if (ip, port) != row[1:]:
                    self.dns.put(old, ip, port)
                self.db.execute('UPDATE names SET ip=?, port=?, seen=? WHERE fqdn=?', (ip, port, time.time(), old))
                return {'name': old, 'token': token}
            if not old:
                if count('') >= MAX_TOTAL:
                    raise Refused(429, 'too_many')
                token = secrets.token_urlsafe(32)
            fqdn = wanted or self.free_name(suffix)
            # dns.used: records someone made by hand are never overwritten.
            holder = self.db.execute('SELECT seen FROM names WHERE fqdn=?', (fqdn,)).fetchone()
            if holder[0] >= since if holder else self.dns.used(fqdn):
                raise Refused(409, 'taken')
            self.db.execute('DELETE FROM names WHERE fqdn=?', (fqdn,))
            if old:
                self.dns.drop(old)
                self.db.execute('DELETE FROM names WHERE fqdn=?', (old,))
            # Recorded first: a half-written claim still expires and gets cleaned.
            self.db.execute('INSERT INTO names VALUES(?,?,?,?,?)', (fqdn, digest(token), ip, 0, time.time()))
            self.dns.put(fqdn, ip, port)
            self.db.execute('UPDATE names SET port=? WHERE fqdn=?', (port, fqdn))
        return {'name': fqdn, 'token': token}

    def release(self, token):
        with self.lock:
            row = self.db.execute('SELECT fqdn FROM names WHERE token=?', (digest(token),)).fetchone()
            if row:
                self.dns.drop(row[0])
                self.db.execute('DELETE FROM names WHERE fqdn=?', row)
        return {}

    # shortcut: numbers are self-reported; per IP at most 2 servers count, enough while nobody gains from cheating.
    def ping(self, ip, server, players, stopping):
        if type(server) is not str or not ID.fullmatch(server) or type(players) is not int or not 0 <= players <= 500:
            raise Refused(400, 'bad_request')
        with self.lock:
            now = time.time()
            self.db.execute('DELETE FROM running WHERE seen<?', (now - ONLINE,))
            key = digest(server)
            row = self.db.execute('SELECT seen FROM running WHERE id=?', (key,)).fetchone()
            if not row and self.db.execute('SELECT COUNT(*) FROM running WHERE ip=?', (ip,)).fetchone()[0] >= MAX_PER_IP:
                raise Refused(429, 'too_many')
            if row:
                self.db.execute('UPDATE totals SET seconds=seconds+?', (now - row[0],))
            if stopping:
                self.db.execute('DELETE FROM running WHERE id=?', (key,))
            else:
                self.db.execute('INSERT OR REPLACE INTO running VALUES(?,?,?,?)', (key, ip, players, now))
        return {}

    def stats(self):
        with self.lock:
            servers, players = self.db.execute('SELECT COUNT(*), COALESCE(SUM(players), 0) FROM running WHERE seen>=?',
                                               (time.time() - ONLINE,)).fetchone()
            seconds = self.db.execute('SELECT seconds FROM totals').fetchone()[0]
        return {'servers': servers, 'players': players, 'hours': int(seconds // 3600)}

    def known(self, fqdn):
        return self.db.execute('SELECT 1 FROM names WHERE fqdn=?', (fqdn,)).fetchone()

    def free_name(self, suffix):
        while True:
            a, b = secrets.choice(WORDS), secrets.choice(WORDS)
            if a != b and not self.known(f'{a}-{b}.{suffix}'):
                return f'{a}-{b}.{suffix}'

    def expire(self):
        for (fqdn,) in self.db.execute('SELECT fqdn FROM names WHERE seen<? LIMIT 5',
                                       (time.time() - KEEP,)).fetchall():
            self.dns.drop(fqdn)
            self.db.execute('DELETE FROM names WHERE fqdn=?', (fqdn,))


def digest(token):
    return hashlib.sha256(str(token).encode()).hexdigest()


def handler(book):
    hits = {}

    class Handler(BaseHTTPRequestHandler):
        timeout = 20

        def do_GET(self):
            if self.path == '/api/stats':
                self.reply(200, book.stats())
            else:
                self.reply(404, {'error': 'not_found'})

        def do_POST(self):
            if self.path == '/api/ping':
                self.serve(lambda ip, body: book.ping(ip, body.get('id'), body.get('players'), body.get('stop') is True))
            else:
                self.serve(lambda ip, body: book.claim(
                    ip, body.get('port'), body.get('token'), body.get('name') or '', body.get('suffix') or SUFFIXES[0]))

        def do_DELETE(self):
            self.serve(lambda ip, body: book.release(body.get('token')))

        def serve(self, action):
            try:
                if self.path not in ('/api/address', '/api/ping'):
                    raise Refused(404, 'not_found')
                # Only Caddy reaches this port; it sets X-Forwarded-For from the real peer.
                ip = (self.headers.get('x-forwarded-for') or self.client_address[0]).split(',')[-1].strip()
                minute = int(time.time() // 60)
                if len(hits) > 10000:
                    hits.clear()
                since, n = hits.get(ip, (minute, 0))
                n = n + 1 if since == minute else 1
                hits[ip] = (minute, n)
                if n > 20:
                    raise Refused(429, 'slow_down')
                size = int(self.headers.get('content-length') or 0)
                if not 0 < size <= 1024:
                    raise Refused(400, 'bad_request')
                body = json.loads(self.rfile.read(size))
                if not isinstance(body, dict):
                    raise Refused(400, 'bad_request')
                self.reply(200, action(ip, body))
            except Refused as e:
                self.reply(e.status, {'error': e.reason})
            except ValueError:
                self.reply(400, {'error': 'bad_request'})
            except Exception as e:
                print('error:', type(e).__name__, e, flush=True)
                self.reply(503, {'error': 'unavailable'})

        def reply(self, status, data):
            out = json.dumps(data).encode()
            self.send_response(status)
            self.send_header('content-type', 'application/json')
            self.send_header('content-length', str(len(out)))
            self.end_headers()
            self.wfile.write(out)

        def log_message(self, *args):  # no IP logs
            pass

    return Handler


if __name__ == '__main__':
    key = open(os.environ['ANTACLOUD_KEY_FILE']).readline().strip()
    book = Book(os.environ.get('DB', 'names.sqlite'), AntaCloud(key))
    ThreadingHTTPServer(('127.0.0.1', int(os.environ.get('PORT', 18790))), handler(book)).serve_forever()
