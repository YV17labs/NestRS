use lettre::transport::smtp::authentication::Mechanism;

use super::sign_in::TokenMechanism;

/// What the server offers, as its answer to EHLO lists it: read here, since lettre's
/// own reading keeps no SIZE.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct SmtpOffer {
    pub(super) starttls: bool,
    pub(super) eight_bit: bool,
    pub(super) smtp_utf8: bool,
    /// The largest mail taken, in octets, where SIZE is offered: 0 where it names no
    /// limit, or none that can be read.
    pub(super) size: Option<u64>,
    plain: bool,
    login: bool,
    oauthbearer: bool,
    xoauth2: bool,
}

impl SmtpOffer {
    /// Each extension is on a line of its own, told by its first word whatever its
    /// case.
    pub(super) fn read<'a>(lines: impl IntoIterator<Item = &'a str>) -> Self {
        let mut offer = Self::default();
        for line in lines {
            let mut words = line.split_whitespace().map(str::to_ascii_uppercase);
            match words.next().as_deref() {
                Some("STARTTLS") => offer.starttls = true,
                Some("8BITMIME") => offer.eight_bit = true,
                Some("SMTPUTF8") => offer.smtp_utf8 = true,
                Some("SIZE") => {
                    let limit = words.next().and_then(|limit| limit.parse().ok());
                    offer.size = Some(limit.unwrap_or(0));
                }
                Some("AUTH") => {
                    for mechanism in words {
                        match mechanism.as_str() {
                            "PLAIN" => offer.plain = true,
                            "LOGIN" => offer.login = true,
                            "OAUTHBEARER" => offer.oauthbearer = true,
                            "XOAUTH2" => offer.xoauth2 = true,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        offer
    }

    /// How a password is sent: by PLAIN, else by LOGIN, else not at all.
    pub(super) fn password_mechanism(&self) -> Option<Mechanism> {
        if self.plain {
            Some(Mechanism::Plain)
        } else {
            self.login.then_some(Mechanism::Login)
        }
    }

    /// How a token is sent: by the standard's OAUTHBEARER, else by XOAUTH2, else not
    /// at all.
    pub(super) fn token_mechanism(&self) -> Option<TokenMechanism> {
        if self.oauthbearer {
            Some(TokenMechanism::OAuthBearer)
        } else {
            self.xoauth2.then_some(TokenMechanism::XOAuth2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offer_is_read_by_the_first_word_of_each_line_whatever_its_case() {
        let read = SmtpOffer::read(["8bitmime", "SmtpUtf8", "size many", "auth plain LOGIN", ""]);
        let offered = SmtpOffer {
            eight_bit: true,
            smtp_utf8: true,
            size: Some(0),
            plain: true,
            login: true,
            ..SmtpOffer::default()
        };
        assert_eq!(read, offered);
        assert_eq!(
            SmtpOffer::read(["AUTH=PLAIN", "XSIZE 3"]),
            SmtpOffer::default()
        );
    }
}
