//! Email verification is only for registration. A proof never unlocks an account.
use crate::{
    App, Tx,
    web::{conflict, invalid, unavailable},
};
use anyhow::{Context, Result, ensure};
use chat_protocol::{
    api::*,
    crypto::{hash, random},
    *,
};
use lettre::{
    Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::Mailbox,
    transport::smtp::{
        authentication::Credentials,
        client::{Tls, TlsParameters, TlsVersion},
    },
};
use minicbor::{Decode, Encode};
use redis::AsyncCommands;
use sqlx::PgPool;
use std::{env, net::IpAddr, time::Duration};

const INVITE: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const WRONG_OTP: &str = "incorrect or expired verification code";
const WRONG_INVITE: &str = "invitation required, expired or already used";

pub struct Mailer {
    from: Mailbox,
    transport: AsyncSmtpTransport<Tokio1Executor>,
}

fn option(name: &str) -> Option<String> {
    env::var(name).ok().filter(|s| !s.is_empty())
}

fn encryption(host: &str, mode: &str) -> Result<(Tls, u16)> {
    if mode == "plain" {
        ensure!(
            host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()),
            "plaintext SMTP is allowed only on numeric loopback"
        );
        return Ok((Tls::None, 25));
    }
    let tls = TlsParameters::builder(host.to_owned())
        .set_min_tls_version(TlsVersion::Tlsv13)
        .build_rustls()?;
    match mode {
        "tls" => Ok((Tls::Wrapper(tls), 465)),
        "starttls" => Ok((Tls::Required(tls), 587)),
        _ => anyhow::bail!("CHAT_SMTP_SECURITY must be tls, starttls or plain"),
    }
}

impl Mailer {
    pub fn from_env() -> Result<Option<Self>> {
        let Some(host) = option("CHAT_SMTP_HOST") else {
            return Ok(None);
        };
        let from = option("CHAT_SMTP_FROM")
            .context("set CHAT_SMTP_FROM")?
            .parse()?;
        let mode = option("CHAT_SMTP_SECURITY").unwrap_or_else(|| "tls".into());
        let (tls, default_port) = encryption(&host, &mode)?;
        let port = option("CHAT_SMTP_PORT")
            .map(|s| s.parse::<u16>())
            .transpose()?
            .unwrap_or(default_port);
        ensure!(port > 0, "invalid SMTP port");
        let mut smtp = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&host)
            .tls(tls)
            .port(port)
            .timeout(Some(Duration::from_secs(12)));
        match (option("CHAT_SMTP_USERNAME"), option("CHAT_SMTP_PASSWORD")) {
            (Some(user), Some(password)) => {
                smtp = smtp.credentials(Credentials::new(user, password))
            }
            (None, None) => {}
            _ => anyhow::bail!("set both SMTP username and password, or neither"),
        }
        Ok(Some(Self {
            from,
            transport: smtp.build(),
        }))
    }

    async fn send(&self, email: Address, code: &str) -> Result<()> {
        let message = Message::builder()
            .from(self.from.clone())
            .to(Mailbox::new(None, email))
            .subject("Verify your email for chat · 验证注册邮箱")
            .header(lettre::message::header::ContentType::TEXT_PLAIN)
            .body(format!(
                "Your chat registration code is {code}.\n\
                 It expires in 10 minutes. Do not share it.\n\
                 If you did not request this email, you can ignore it.\n\n\
                 你的 chat 注册验证码为 {code}，10 分钟内有效。请勿与他人分享。\n\
                 若非本人操作，请忽略此邮件。\n"
            ))?;
        tokio::time::timeout(Duration::from_secs(30), self.transport.send(message)).await??;
        Ok(())
    }
}

fn invite_code() -> String {
    random::<10>()
        .into_iter()
        .map(|n| INVITE[(n & 31) as usize] as char)
        .collect()
}

pub async fn invite(db: &PgPool) -> Result<()> {
    let code = invite_code();
    let digest = hash("registration-invite", &code);
    sqlx::query("INSERT INTO registration_invites(digest) VALUES($1)")
        .bind(&digest[..])
        .execute(db)
        .await?;
    println!("{code}");
    Ok(())
}

fn otp() -> String {
    let mut result = String::with_capacity(6);
    while result.len() < 6 {
        let [b] = random();
        if b < 250 {
            result.push((b'0' + b % 10) as char);
        }
    }
    result
}

fn key(purpose: &str, value: impl Encode<()>) -> String {
    format!("chat:{purpose}:{}", format_bytes(&hash(purpose, value)[..]))
}

#[derive(Encode, Decode)]
pub struct Verified {
    #[n(0)]
    pub email: String,
    #[n(1)]
    invitation: Option<Hash>,
}

impl Verified {
    pub async fn consume(&self, tx: &mut Tx<'_>, account: Id) -> Result<()> {
        if let Some(digest) = &self.invitation {
            let updated = sqlx::query(
                "UPDATE registration_invites SET used_by=$2
                 WHERE digest=$1 AND used_by IS NULL AND expires_at>clock_timestamp()",
            )
            .bind(&digest[..])
            .bind(account.uuid())
            .execute(&mut **tx)
            .await?;
            ensure!(updated.rows_affected() == 1, invalid(WRONG_INVITE));
        }
        Ok(())
    }
}

impl App {
    pub async fn request_otp(&self, email: String, invite: Option<String>) -> Result<Token> {
        let mailer = self
            .mail
            .as_ref()
            .ok_or_else(|| unavailable("email registration is not configured"))?;
        let email = email.trim();
        ensure!(
            email.len() <= 254 && email.is_ascii() && !email.chars().any(char::is_whitespace),
            invalid("enter a valid email address")
        );
        let address = email
            .parse::<Address>()
            .map_err(|_| invalid("enter a valid email address"))?;
        let invitation = if let Some(code) = invite {
            let code = code.trim().to_ascii_uppercase();
            ensure!(
                code.len() == 10 && code.bytes().all(|b| INVITE.contains(&b)),
                invalid(WRONG_INVITE)
            );
            let digest = hash("registration-invite", code);
            let valid: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM registration_invites WHERE digest=$1 AND used_by IS NULL AND expires_at>now())")
                .bind(&digest[..]).fetch_one(&self.db).await?;
            ensure!(valid, invalid(WRONG_INVITE));
            Some(digest)
        } else {
            ensure!(self.settings.open_registration, invalid(WRONG_INVITE));
            None
        };
        let name = email.to_ascii_lowercase();
        self.throttle(&key("mail-delay", &name), 1, 30).await?;
        self.throttle(&key("mail-hour", &name), 6, 3600).await?;
        let token: Token = random().into();
        let id = key("email-request", token);
        let latest = key("latest-email", &name);
        let code = otp();
        let digest = hash("email-otp", (token, &code));
        let data = pack(Verified {
            email: email.to_owned(),
            invitation,
        });
        // Supersede a previous code for the same address. Only hashed request
        // secrets and a keyed digest of the six digits reach Valkey.
        let mut kv = self.kv.clone();
        let _: () = redis::cmd("EVAL")
            .arg(
                "local previous=redis.call('GET',KEYS[2])
                  if previous then redis.call('DEL',previous) end
                  redis.call('SET',KEYS[2],KEYS[1],'EX',ARGV[3])
                  redis.call('HSET',KEYS[1],'code',ARGV[1],'info',ARGV[2],'left',5)
                  redis.call('EXPIRE',KEYS[1],ARGV[3])",
            )
            .arg(2)
            .arg(&id)
            .arg(&latest)
            .arg(&digest[..])
            .arg(data)
            .arg(OTP_TTL)
            .query_async(&mut kv)
            .await?;
        if mailer.send(address, &code).await.is_err() {
            let _: usize = kv.del(id).await?;
            tracing::warn!("registration email could not be sent");
            return Err(unavailable("email delivery failed. Try again later"));
        }
        Ok(token)
    }

    pub async fn verify_otp(&self, token: Token, code: &str) -> Result<RegistrationTicket> {
        ensure!(
            code.len() == 6 && code.bytes().all(|n| n.is_ascii_digit()),
            invalid(WRONG_OTP)
        );
        let digest = hash("email-otp", (token, code));
        let mut kv = self.kv.clone();
        let raw: Option<Vec<u8>> = redis::cmd("EVAL")
            .arg(
                "local expected=redis.call('HGET',KEYS[1],'code')
                  if not expected then return nil end
                  if expected==ARGV[1] then
                    local data=redis.call('HGET',KEYS[1],'info')
                    redis.call('DEL',KEYS[1])
                    return data
                  end
                  if redis.call('HINCRBY',KEYS[1],'left',-1)<=0 then redis.call('DEL',KEYS[1]) end
                  return nil",
            )
            .arg(1)
            .arg(key("email-request", token))
            .arg(&digest[..])
            .query_async(&mut kv)
            .await?;
        let data = raw.ok_or_else(|| invalid(WRONG_OTP))?;
        let verified: Verified = unpack(&data)?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT FROM accounts WHERE lower(email)=lower($1))")
                .bind(&verified.email)
                .fetch_one(&self.db)
                .await?;
        ensure!(
            !exists,
            conflict("this email is already registered. Log in with your username")
        );
        let ticket = RegistrationTicket {
            account: Id::new(),
            proof: random().into(),
        };
        let _: () = kv
            .set_ex(
                key("registration-ticket", (ticket.account, ticket.proof)),
                data,
                SIGNUP_TTL,
            )
            .await?;
        Ok(ticket)
    }

    pub async fn verified(&self, id: Id, proof: Token) -> Result<(String, Verified)> {
        let ticket = key("registration-ticket", (id, proof));
        let raw: Option<Vec<u8>> = self.kv.clone().get(&ticket).await?;
        let data: Verified = unpack(&raw.ok_or_else(|| invalid("verify your email again"))?)?;
        ensure!(
            self.settings.open_registration || data.invitation.is_some(),
            invalid(WRONG_INVITE)
        );
        Ok((ticket, data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_secrets_and_transport() {
        for _ in 0..32 {
            let code = invite_code();
            assert!(code.len() == 10 && code.bytes().all(|b| INVITE.contains(&b)));
            let digits = otp();
            assert!(digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_digit()));
        }
        assert!(encryption("mail.example.org", "plain").is_err());
        assert!(encryption("127.0.0.1", "plain").is_ok());
    }
}
