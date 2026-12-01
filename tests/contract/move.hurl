# The pages served on one host after leaving another, the protocol surface staying
# where it was.
#
# Hosts: {{web}} serves the pages, {{former}} the host they left, {{public}} the
# protocol surface (MCP, OAuth, /api/, /.well-known/). Every request names its host
# in `Host` and goes to {{web_base}} or {{former_base}}: the host's own https
# origin, or one address serving every host. Cookies go by hand, a `Secure` one
# never coming back over plain http, and one at a time, since over https the
# client's own jar sends what it holds beside them. {{email}} and {{password}} are
# the test account's.

# ── The former host sends a page to the same path and query on the web host ──
GET {{former_base}}/decision-search?q=bail%20commercial&page=2
Host: {{former}}
HTTP 301
[Asserts]
header "Location" == "https://{{web}}/decision-search?q=bail%20commercial&page=2"
header "Cache-Control" == "private, no-store"

GET {{former_base}}/norm/fr/code-civil/1240
Host: {{former}}
HTTP 301
[Asserts]
header "Location" == "https://{{web}}/norm/fr/code-civil/1240"
header "Cache-Control" == "private, no-store"

# Any other method keeps its body through a 308.
POST {{former_base}}/internal/landings
Host: {{former}}
HTTP 308
[Asserts]
header "Location" == "https://{{web}}/internal/landings"
header "Cache-Control" == "private, no-store"

# ── A preference alone crosses in the address, with no token ────────────────
GET {{former_base}}/decision-search?q=bail
Host: {{former}}
Cookie: lj-lang=de
HTTP 302
[Asserts]
header "Location" == "https://{{web}}/internal/auth/handoff?next=%2Fdecision-search%3Fq%3Dbail&lang=de"
header "Cache-Control" == "private, no-store"
cookie "__Host-lj_session[Max-Age]" == 0
cookie "lj-lang[Max-Age]" == 0
cookie "lj-jurisdiction[Max-Age]" == 0

# ── A session crosses once, as a token spent on the web host ─────────────────
POST {{former_base}}/internal/auth/login
Host: {{former}}
[FormParams]
email: {{email}}
password: {{password}}
next: /decision-search
HTTP 303
[Captures]
former_session: cookie "__Host-lj_session"

GET {{former_base}}/decision-search?q=bail
Host: {{former}}
Cookie: __Host-lj_session={{former_session}}
HTTP 302
[Captures]
handoff: header "Location" regex "^https://[^/]+(/internal/auth/handoff\\?.*)$"
[Asserts]
header "Location" matches "^https://{{web}}/internal/auth/handoff\\?next=%2Fdecision-search%3Fq%3Dbail&t=[A-Za-z0-9_-]{43}$"
header "Cache-Control" == "private, no-store"
cookie "__Host-lj_session[Max-Age]" == 0
cookie "lj-lang[Max-Age]" == 0
cookie "lj-jurisdiction[Max-Age]" == 0

# The former host's session is closed by the crossing.
GET {{web_base}}/internal/me
Host: {{web}}
Cookie: __Host-lj_session={{former_session}}
HTTP 401

GET {{web_base}}{{handoff}}
Host: {{web}}
HTTP 302
[Captures]
web_session: cookie "__Host-lj_session"
[Asserts]
header "Location" == "/decision-search?q=bail"
cookie "__Host-lj_session" exists

# Spent once: the same address leads on, signed out.
GET {{web_base}}{{handoff}}
Host: {{web}}
HTTP 302
[Asserts]
header "Location" == "/decision-search?q=bail"
cookie "__Host-lj_session" not exists

POST {{web_base}}/internal/auth/logout
Host: {{web}}
Cookie: __Host-lj_session={{web_session}}
HTTP 204

# ── The web host sends a protocol path to the public host ────────────────────
GET {{web_base}}/mcp
Host: {{web}}
HTTP 308
[Asserts]
header "Location" == "https://{{public}}/mcp"
header "Cache-Control" == "private, no-store"

POST {{web_base}}/mcp
Host: {{web}}
HTTP 308
[Asserts]
header "Location" == "https://{{public}}/mcp"

GET {{web_base}}/api/search?query=usufruit&limit=1
Host: {{web}}
HTTP 308
[Asserts]
header "Location" == "https://{{public}}/api/search?query=usufruit&limit=1"

POST {{web_base}}/oauth/token
Host: {{web}}
HTTP 308
[Asserts]
header "Location" == "https://{{public}}/oauth/token"

GET {{web_base}}/.well-known/oauth-authorization-server
Host: {{web}}
HTTP 308
[Asserts]
header "Location" == "https://{{public}}/.well-known/oauth-authorization-server"

# ── Both hosts: the crawler policy names the web host's sitemap ──────────────
GET {{former_base}}/robots.txt
Host: {{former}}
HTTP 200
[Asserts]
body contains "Sitemap: https://{{web}}/sitemap.xml"

GET {{web_base}}/robots.txt
Host: {{web}}
HTTP 200
[Asserts]
body contains "Sitemap: https://{{web}}/sitemap.xml"

# ── A sign-in starts on the web host, where its callback comes back ─────────
GET {{former_base}}/internal/auth/google/start?next=/fr
Host: {{former}}
HTTP 301
[Asserts]
header "Location" == "https://{{web}}/internal/auth/google/start?next=/fr"
header "Cache-Control" == "private, no-store"

GET {{web_base}}/internal/auth/google/start
Host: {{web}}
HTTP 303
[Asserts]
header "Location" startsWith "https://accounts.google.com/"
header "Location" contains "redirect_uri=https%3A%2F%2F{{web}}%2Finternal%2Fauth%2Fgoogle%2Fcallback"

# ── A decision page names the web host in its canonical and every hreflang ───
GET {{web_base}}/internal/search?query=usufruit&limit=1
Host: {{web}}
HTTP 200
[Captures]
decision_id: jsonpath "$.hits[0].id"

GET {{web_base}}/decision/{{decision_id}}
Host: {{web}}
HTTP 308
[Captures]
decision_path: header "Location"

GET {{web_base}}{{decision_path}}
Host: {{web}}
HTTP 200
[Asserts]
xpath "string(//link[@rel='canonical']/@href)" == "https://{{web}}{{decision_path}}"
xpath "count(//link[@rel='alternate'][@hreflang])" >= 2
xpath "count(//link[@rel='alternate'][@hreflang][not(starts-with(@href, 'https://{{web}}/'))])" == 0
