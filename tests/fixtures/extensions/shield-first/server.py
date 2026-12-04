# The Shield-first check's server (README.md): serves page.html, answers the redirects, prints
# what it hears. Run it with `python -I server.py` from this folder.
import http.server, os
DIR = os.path.dirname(os.path.abspath(__file__))
TRACKER = 'https://ad.doubleclick.net/favicon.ico'
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        print('GET', self.path, flush=True)
        if self.path.startswith('/server-redirect-ok'):
            self.send_response(302); self.send_header('Location', 'https://example.org/?via=302'); self.end_headers(); return
        if self.path.startswith('/server-redirect'):
            self.send_response(302); self.send_header('Location', TRACKER + '?via=302'); self.end_headers(); return
        if self.path.startswith('/redirect-'):
            # Reached only when the extension's redirect did not happen.
            self.send_response(200); self.send_header('Content-Type', 'text/plain'); self.end_headers(); self.wfile.write(b'not redirected'); return
        body = open(os.path.join(DIR, 'page.html'), 'rb').read()
        self.send_response(200); self.send_header('Content-Type', 'text/html'); self.end_headers(); self.wfile.write(body)
    def do_POST(self):
        n = int(self.headers.get('Content-Length', 0)); print('REPORT', self.rfile.read(n).decode(), flush=True)
        self.send_response(204); self.end_headers()
http.server.ThreadingHTTPServer(('127.0.0.1', 47817), H).serve_forever()
