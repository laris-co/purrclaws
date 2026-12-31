//! The few pages that are shown before anybody is in: sign in, set a password, wait, not allowed. Plain HTML with its own
//! small script, because the app itself (its bundle) is for people who are in.

use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};

use super::pair::random;
use super::signin::{self, Mode, Way};
use crate::App;

/// Text as it may stand in HTML, in an attribute too.
pub fn esc(s: &str) -> String {
    s.chars().fold(String::with_capacity(s.len()), |mut out, c| {
        match c {
            '&' | '<' | '>' | '"' | '\'' => out.push_str(&format!("&#{};", u32::from(c))),
            c => out.push(c),
        }
        out
    })
}

const STYLE: &str = r#"<style>body{font:16px/1.5 system-ui;background:#16130f;color:#f4ead8;display:grid;place-items:center;min-height:100vh;margin:0}
.c{max-width:360px;width:100%;padding:24px;box-sizing:border-box;text-align:center}input{width:100%;box-sizing:border-box;margin:6px 0;padding:10px 12px;border-radius:10px;border:1px solid #4a4033;background:#221d17;color:inherit;font:inherit}
button,a.b{display:block;box-sizing:border-box;width:100%;margin:8px 0 0;padding:10px;border-radius:10px;border:0;background:#e0a458;color:#1d1b2e;font:600 16px system-ui;cursor:pointer;text-decoration:none}button.alt,a.b{background:#2a241c;color:#f4ead8;border:1px solid #4a4033}
code{background:#2a241c;padding:2px 6px;border-radius:6px}.e{color:#ff9b8a;min-height:1.5em}hr{border:0;border-top:1px solid #3a3229;margin:20px 0}small{opacity:.7}</style>"#;

/// One of these pages. `body` is HTML: anything that came from outside goes through [`esc`] first.
pub fn page(status: u16, title: &str, body: &str) -> Response {
    let title = esc(title);
    let html = format!(
        "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>purrclaws · {title}</title>\n{STYLE}\n<body><div class=c><div style=\"font-size:44px\">🐱</div><h2 style=\"margin:.3em 0\">{title}</h2>{body}</div>"
    );
    // only our own script runs: whatever got past `esc` would not know the word of this one answer. Nobody else's page gets
    // to dress this one up (`browser::with_headers` says so too, for browsers that know only X-Frame-Options)
    let word = random(16);
    let html = html.replace("<script>", &format!("<script nonce=\"{word}\">"));
    let csp = format!(
        "default-src 'none'; script-src 'nonce-{word}'; style-src 'unsafe-inline'; img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    let headers = [(header::CACHE_CONTROL, "no-store".to_string()), (header::CONTENT_SECURITY_POLICY, csp)];
    (StatusCode::from_u16(status).unwrap_or_default(), headers, Html(html)).into_response()
}

// base64url and back, and the passkey ceremony, for the two pages below (WebAuthn by hand: no bundle before sign-in)
const WEBAUTHN: &str = r#"const b2u=b=>btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');
const u2b=s=>Uint8Array.from(atob(s.replace(/-/g,'+').replace(/_/g,'/')+'==='.slice((s.length+3)%4)),c=>c.charCodeAt(0));
async function post(p,b){const r=await fetch(p,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(b)});const d=await r.json().catch(()=>({}));if(!r.ok)throw new Error(d.error||('HTTP '+r.status));return d}
async function passkey(){const o=await post('/api/auth/passkey/options',{});const c=await navigator.credentials.get({publicKey:{...o,challenge:u2b(o.challenge),allowCredentials:(o.allowCredentials||[]).map(x=>({...x,id:u2b(x.id)}))}});
const r=c.response;await post('/api/auth/passkey/verify',{id:c.id,rawId:b2u(c.rawId),type:c.type,clientExtensionResults:c.getClientExtensionResults(),authenticatorAttachment:c.authenticatorAttachment,response:{clientDataJSON:b2u(r.clientDataJSON),authenticatorData:b2u(r.authenticatorData),signature:b2u(r.signature),userHandle:r.userHandle?b2u(r.userHandle):undefined}})}
const err=e=>document.getElementById('e').textContent=e.message||String(e);"#;

// The two pages below in Thai, by the same choice the app keeps (web/src/lib/i18n.ts), else the browser's language. A page
// that still has `?pair=` in its address was opened with a link that signs nobody in any more.
const THAI: &str = r#"const th=(localStorage.getItem('purrbot-lang')||(navigator.language.startsWith('th')?'th':'en'))==='th';
const W={'Sign in':'เข้าสู่ระบบ','Set your password':'ตั้งรหัสผ่านของคุณ','Sign in with a passkey':'เข้าสู่ระบบด้วย passkey','Set password and open purrclaws':'ตั้งรหัสผ่านแล้วเปิด purrclaws','Name':'ชื่อ','Password':'รหัสผ่าน','New password':'รหัสผ่านใหม่','Same again':'พิมพ์อีกครั้ง'};
if(th){document.querySelectorAll('button,a.b,h2').forEach(e=>{if(W[e.textContent])e.textContent=W[e.textContent]});document.querySelectorAll('input[placeholder]').forEach(e=>{if(W[e.placeholder])e.placeholder=W[e.placeholder]});document.querySelectorAll('[data-th]').forEach(e=>e.innerHTML=e.dataset.th)}
if(new URLSearchParams(location.search).has('pair'))document.getElementById('e').textContent=th?'ลิงก์นี้ใช้ไม่ได้แล้ว มีลิงก์ใหม่กว่านี้':'That link signs nobody in any more: a newer one was made.';"#;

/// The sign-in page: only the ways the sign-in mode leaves open. In "owner only" none: pair, or open it on the computer.
pub fn sign_in(app: &App) -> String {
    let mode = signin::mode(app);
    let form = if mode.opens(Way::Password) {
        r#"<form id=f><input name=login autocomplete=username placeholder="Name" required autocapitalize=none><input name=password type=password autocomplete=current-password placeholder="Password" required><div class=e id=e></div><button>Sign in</button></form>"#
    } else {
        "<div class=e id=e></div>"
    };
    let plugins = if mode.opens(Way::Signin) { signin::outside(app).buttons(app) } else { vec![] };
    let ways: String =
        plugins.iter().map(|p| format!("<a class=b href=\"/api/auth/signin/{}\">{}</a>", esc(&p.id), esc(&p.label))).collect();
    let passkey = if mode.opens(Way::Passkey) { "<button class=alt id=pk type=button>Sign in with a passkey</button>" } else { "" };
    let owner = match mode {
        Mode::Owner => format!("<p>This purrclaws is for its owner only (sign-in: {}).</p>", mode.words()),
        _ => String::new(),
    };
    // in a container no browser is ever "the computer itself": the start prints the link instead
    let (owners_way, in_thai) = if app.settings.container {
        (
            "The owner of this computer: <code>docker compose exec purrclaws purrbot pair</code>, in the purrclaws folder, prints the link that opens it.",
            "เจ้าของเครื่องนี้: รัน <code>docker compose exec purrclaws purrbot pair</code> ในโฟลเดอร์ purrclaws จะได้ลิงก์ที่เปิดเข้าได้",
        )
    } else {
        (
            "The computer's owner: open purrclaws there and pick <b>Pair a phone</b> (or run <code>purrbot pair</code>), then scan its QR code.",
            "เจ้าของเครื่อง: เปิด purrclaws บนเครื่องนั้น เลือก <b>จับคู่มือถือ</b> (หรือรัน <code>purrbot pair</code>) แล้วสแกน QR code",
        )
    };
    format!(
        r#"{owner}{form}{ways}{passkey}<hr><small data-th="{thai}">{owners_way}</small>
<script>{WEBAUTHN}
{THAI}
const f=document.getElementById('f');if(f)f.onsubmit=async ev=>{{ev.preventDefault();const d=new FormData(ev.target);try{{await post('/api/auth/login',{{login:d.get('login'),password:d.get('password')}});location.reload()}}catch(e){{err(e)}}}};
const pk=document.getElementById('pk');if(pk){{if(!window.PublicKeyCredential)pk.style.display='none';pk.onclick=async()=>{{try{{await passkey();location.reload()}}catch(e){{err(e)}}}}}};</script>"#,
        thai = esc(in_thai)
    )
}

/// The page an invite link opens.
pub fn set_password(name: &str, login: &str) -> String {
    let (name, login) = (esc(name), esc(login));
    format!(
        r#"<p>Hello <b>{name}</b>. Your sign-in name is <code>{login}</code>. Pick a password (at least 10 characters).</p>
<form id=f><input type=text name=username value="{login}" autocomplete=username hidden><input name=password type=password autocomplete=new-password placeholder="New password" required minlength=10><input name=again type=password autocomplete=new-password placeholder="Same again" required><div class=e id=e></div><button>Set password and open purrclaws</button></form>
<script>{WEBAUTHN}
{THAI}
document.getElementById('f').onsubmit=async ev=>{{ev.preventDefault();const f=new FormData(ev.target);if(f.get('password')!==f.get('again'))return err(new Error('the two passwords differ'));
const t=new URLSearchParams(location.search).get('invite');try{{await post('/api/auth/invite',{{token:t,password:f.get('password')}});location.replace('/')}}catch(e){{err(e)}}}};</script>"#
    )
}

/// What somebody sees who waits for approval; it opens the app by itself once they are in.
pub fn waiting(login: &str) -> String {
    format!(
        "<p>Hello <b>{}</b>. The admin of this purrclaws has been asked to let you in.</p><p>This page opens purrclaws by itself once you are approved.</p><script>setInterval(async()=>{{const r=await fetch('/api/me');if(r.ok){{const d=await r.json();if(d.status==='approved')location.reload()}}}},5000)</script>",
        esc(login)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_from_outside_is_html() {
        assert_eq!(esc(r#"<b a='1' "&">ก"#), "&#60;b a=&#39;1&#39; &#34;&#38;&#34;&#62;ก");
        assert!(!set_password("<script>x</script>", "\"onload=x").contains("<script>x"));
        assert!(!waiting("<img src=x>").contains("<img"));
    }
}
