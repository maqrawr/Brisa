//! Calculadora del buscador: + - * / ^ %, paréntesis, raíz y pi. Acepta "18 x 24", "15% de 200" y coma decimal.

/// `None` si el texto no es una cuenta (un nombre de app o un número suelto no lo son).
pub fn evaluate(text: &str) -> Option<f64> {
    let tokens = tokens(text)?;
    if !tokens.iter().any(|t| matches!(t, Token::Op(_) | Token::Root)) {
        return None;
    }
    let mut p = Parser { tokens: &tokens, at: 0, depth: 0 };
    let v = p.sum()?;
    (p.at == tokens.len() && v.is_finite()).then_some(v)
}

/// Sin colas de ceros ni ruido binario: 0.1 + 0.2 es 0.3.
pub fn format(v: f64) -> String {
    if v != 0.0 && !(1e-6..1e15).contains(&v.abs()) {
        return format!("{v:.6e}");
    }
    let digits = (11 - v.abs().max(1.0).log10().floor() as i32).max(0) as usize;
    let s = format!("{v:.digits$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    if s == "-0" { "0".into() } else { s.into() }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Token {
    Number(f64),
    Op(char),
    Root,
    Open,
    Close,
}

fn tokens(text: &str) -> Option<Vec<Token>> {
    let text = text.trim().trim_end_matches('=').to_lowercase();
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        out.push(match c {
            ' ' => continue,
            '0'..='9' | '.' | ',' => {
                let from = i - 1;
                while i < chars.len() && matches!(chars[i], '0'..='9' | '.' | ',') {
                    i += 1;
                }
                Token::Number(number(&chars[from..i])?)
            }
            '+' | '-' | '*' | '/' | '^' | '%' => Token::Op(c),
            '−' | '–' => Token::Op('-'),
            '×' | '·' => Token::Op('*'),
            '÷' | ':' => Token::Op('/'),
            '√' => Token::Root,
            '(' => Token::Open,
            ')' => Token::Close,
            'a'..='z' | 'í' | 'π' => {
                let from = i - 1;
                while i < chars.len() && chars[i].is_alphabetic() {
                    i += 1;
                }
                match chars[from..i].iter().collect::<String>().as_str() {
                    "x" | "por" => Token::Op('*'),
                    // "15% de 200"
                    "de" if out.last() == Some(&Token::Op('%')) => Token::Op('*'),
                    "raiz" | "raíz" | "sqrt" => Token::Root,
                    "pi" | "π" => Token::Number(std::f64::consts::PI),
                    _ => return None,
                }
            }
            _ => return None,
        });
    }
    Some(out)
}

/// "1,5" y "1.5" son lo mismo; con los dos signos, o uno repetido, el primero separa miles.
fn number(chars: &[char]) -> Option<f64> {
    let s: String = chars.iter().collect();
    let last = s.rfind(['.', ',']);
    let count = |c| s.matches(c).count();
    let decimal = match last {
        Some(i) if count(&s[i..=i]) == 1 => Some(i),
        _ => None,
    };
    let clean: String = s.char_indices().filter_map(|(i, c)| if c.is_ascii_digit() { Some(c) } else { (Some(i) == decimal).then_some('.') }).collect();
    clean.parse().ok()
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<Token> {
        self.tokens.get(self.at).copied()
    }

    fn take(&mut self, op: char) -> bool {
        let yes = self.peek() == Some(Token::Op(op));
        self.at += yes as usize;
        yes
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            let sign = if self.take('+') {
                1.0
            } else if self.take('-') {
                -1.0
            } else {
                return Some(v);
            };
            let from = self.at;
            let right = self.product()?;
            // Como en una calculadora: 200 + 10% suma el 10% de 200.
            let percent = self.at == from + 2 && self.tokens[from + 1] == Token::Op('%');
            v += sign * if percent { v * right } else { right };
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            if self.take('*') {
                v *= self.unary()?;
            } else if self.take('/') {
                v /= self.unary()?;
            } else if self.peek() == Some(Token::Open) {
                v *= self.unary()?; // 2(3+4)
            } else {
                return Some(v);
            }
        }
    }

    fn unary(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 64 {
            return None;
        }
        let v = if self.take('-') {
            -self.unary()?
        } else if self.take('+') {
            self.unary()?
        } else if self.peek() == Some(Token::Root) {
            self.at += 1;
            self.unary()?.sqrt()
        } else {
            self.power()?
        };
        self.depth -= 1;
        Some(v)
    }

    fn power(&mut self) -> Option<f64> {
        let mut v = match self.peek()? {
            Token::Number(n) => {
                self.at += 1;
                n
            }
            Token::Open => {
                self.at += 1;
                let v = self.sum()?;
                if self.peek()? != Token::Close {
                    return None;
                }
                self.at += 1;
                v
            }
            _ => return None,
        };
        while self.take('%') {
            v /= 100.0;
        }
        if self.take('^') {
            v = v.powf(self.unary()?);
        }
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calc(s: &str) -> String {
        evaluate(s).map_or("-".into(), format)
    }

    #[test]
    fn everyday_sums() {
        for (q, a) in [
            ("18 x 24", "432"),
            ("18*24=", "432"),
            ("2+3*4", "14"),
            ("(2+3)*4", "20"),
            ("-2^2", "-4"),
            ("2^3^2", "512"),
            ("0.1+0.2", "0.3"),
            ("1,5 + 1.5", "3"),
            ("1,234,567 + 1", "1234568"),
            ("1.234,50 * 2", "2469"),
            ("15% de 200", "30"),
            ("200 + 10%", "220"),
            ("200 - 10% * 2", "199.8"),
            ("raíz(16) + √9", "7"),
            ("2(3+4)", "14"),
            ("10 / 4", "2.5"),
            ("100000 * 100000", "10000000000"),
        ] {
            assert_eq!(calc(q), a, "{q}");
        }
    }

    #[test]
    fn what_is_not_a_sum() {
        for q in ["", "42", "discord", "7-zip", "x", "1/0", "2+", "(2+3", "2 3 +", "raiz(-1)", "de 5"] {
            assert_eq!(calc(q), "-", "{q}");
        }
        assert_eq!(evaluate(&"(".repeat(100_000)), None);
        assert_eq!(evaluate(&"-".repeat(100_000)), None);
    }
}
