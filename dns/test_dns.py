import time, unittest
from easycube_dns import Book, Refused, KEEP, ONLINE


class Fake:
    def __init__(self):
        self.records = {}

    def used(self, fqdn):
        return fqdn in self.records

    def put(self, fqdn, ip, port):
        self.records[fqdn] = (ip, port)

    def drop(self, fqdn):
        self.records.pop(fqdn, None)


class T(unittest.TestCase):
    def test_claim_update_release_expire(self):
        dns = Fake()
        book = Book(':memory:', dns)
        a = book.claim('8.8.8.8', 25565, None)
        self.assertRegex(a['name'], r'^[a-z]+-[a-z]+\.mc\.cube\.yt$')
        again = book.claim('1.1.1.1', 25570, a['token'])
        self.assertEqual(again, a)
        self.assertEqual(list(dns.records.values()), [('1.1.1.1', 25570)])
        for ip in ('127.0.0.1', '10.0.0.1', '::1', 'x'):
            self.assertRaises(Refused, book.claim, ip, 25565, None)
        for port in (80, 70000, '25565', True):
            self.assertRaises(Refused, book.claim, '8.8.8.8', port, None)
        for _ in range(2):
            book.claim('9.9.9.9', 25565, None)
        self.assertRaises(Refused, book.claim, '9.9.9.9', 25565, None)
        book.release('wrong')
        self.assertEqual(len(dns.records), 3)
        book.release(a['token'])
        self.assertEqual(len(dns.records), 2)
        book.db.execute('UPDATE names SET seen=?', (time.time() - KEEP - 1,))
        book.claim('4.4.4.4', 25565, None)
        self.assertEqual(len(dns.records), 1)

    def test_offline_names_can_be_taken(self):
        dns = Fake()
        book = Book(':memory:', dns)
        sleep = lambda: book.db.execute('UPDATE names SET seen=?', (time.time() - ONLINE - 1,))
        a = book.claim('8.8.8.8', 25565, None, 'bloc', 'mc.cube.yt')
        self.assertRaises(Refused, book.claim, '1.1.1.1', 25565, None, 'bloc', 'mc.cube.yt')
        sleep()
        b = book.claim('1.1.1.1', 25565, None, 'bloc', 'mc.cube.yt')
        self.assertEqual(dns.records['bloc.mc.cube.yt'], ('1.1.1.1', 25565))
        self.assertRaises(Refused, book.claim, '8.8.8.8', 25565, a['token'], 'bloc', 'mc.cube.yt')
        book.release(a['token'])
        self.assertIn('bloc.mc.cube.yt', dns.records)
        # two sleeping names plus two new ones must not all come back
        first = [book.claim('9.9.9.9', 25565, None) for _ in range(2)]
        sleep()
        for _ in range(2):
            book.claim('9.9.9.9', 25565, None)
        self.assertRaises(Refused, book.claim, '9.9.9.9', 25565, first[0]['token'])

    def test_counters(self):
        book = Book(':memory:', Fake())
        a, b, c = 'a' * 32, 'b' * 32, 'c' * 32
        later = lambda s: book.db.execute('UPDATE running SET seen=seen-?', (s,))
        book.ping('8.8.8.8', a, 2, False)
        book.ping('8.8.8.8', b, 3, False)
        self.assertRaises(Refused, book.ping, '8.8.8.8', c, 1, False)
        self.assertRaises(Refused, book.ping, '1.1.1.1', 'x', 1, False)
        self.assertRaises(Refused, book.ping, '1.1.1.1', c, 10 ** 9, False)
        self.assertEqual(book.stats(), {'servers': 2, 'players': 5, 'hours': 0})
        # 30 minutes-long stretches: each server's time adds up
        for _ in range(12):
            later(150)
            book.ping('8.8.8.8', a, 2, False)
            book.ping('8.8.8.8', b, 3, False)
        later(150)
        book.ping('8.8.8.8', a, 0, True)
        book.ping('8.8.8.8', b, 0, True)
        self.assertEqual(book.stats(), {'servers': 0, 'players': 0, 'hours': 1})
        # silence longer than ONLINE counts for nothing
        book.ping('8.8.8.8', a, 0, False)
        later(10 ** 6)
        book.ping('8.8.8.8', a, 0, False)
        self.assertEqual(book.stats()['hours'], 1)

    def test_chosen_names(self):
        dns = Fake()
        book = Book(':memory:', dns)
        a = book.claim('8.8.8.8', 25565, None, 'bloc', 'ez.cube.yt')
        self.assertEqual(a['name'], 'bloc.ez.cube.yt')
        self.assertRaises(Refused, book.claim, '1.1.1.1', 25565, None, 'bloc', 'ez.cube.yt')
        self.assertEqual(book.claim('1.1.1.1', 25565, None, 'bloc', 'gg.paw.lat')['name'], 'bloc.gg.paw.lat')
        renamed = book.claim('8.8.8.8', 25565, a['token'], 'brique', 'mc.paw.lat')
        self.assertEqual(renamed['name'], 'brique.mc.paw.lat')
        self.assertNotIn('bloc.ez.cube.yt', dns.records)
        dns.records['mine.gg.cube.yt'] = ('2.2.2.2', 1)
        for name, suffix in [('mine', 'gg.cube.yt'), ('paypal', 'mc.cube.yt'), ('a', 'mc.cube.yt'),
                             ('x--y', 'mc.cube.yt'), ('a.b', 'mc.cube.yt'), ('ok-name', 'cube.yt')]:
            self.assertRaises(Refused, book.claim, '8.8.4.4', 25565, None, name, suffix)
        self.assertEqual(dns.records['mine.gg.cube.yt'], ('2.2.2.2', 1))


unittest.main()
