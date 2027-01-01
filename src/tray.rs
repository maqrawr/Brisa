//! Lo que los programas dicen de sus iconos de la bandeja, sin nada de Windows.
//!
//! Llega como el bloque que manda `Shell_NotifyIcon`: una firma, la orden y un `NOTIFYICONDATAW` con los
//! identificadores en 32 bits, sea cual sea el programa.

const SIGNATURE: u32 = 0x3475_3423;
const HAS_CALLBACK: u32 = 1;
const HAS_ICON: u32 = 2;
const HAS_TIP: u32 = 4;
const HAS_STATE: u32 = 8;
const HAS_GUID: u32 = 0x20;
const STATE_HIDDEN: u32 = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Order {
    Add,
    Modify,
    Delete,
    Version,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Notice {
    pub order: Order,
    pub window: u32,
    pub id: u32,
    pub guid: Option<u128>,
    pub callback: Option<u32>,
    pub icon: Option<u32>,
    pub tip: Option<String>,
    pub hidden: Option<bool>,
    pub version: u32,
}

pub fn parse(bytes: &[u8]) -> Option<Notice> {
    let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    if number(0)? != SIGNATURE {
        return None;
    }
    let order = match number(4)? {
        0 => Order::Add,
        1 => Order::Modify,
        2 => Order::Delete,
        4 => Order::Version,
        _ => return None,
    };
    let field = |at: usize| number(8 + at);
    let flags = field(12)?;
    let has = |flag: u32| flags & flag != 0;
    let tip = || -> Option<String> {
        let units: Vec<u16> = bytes.get(32..288)?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|c| *c != 0).collect();
        let text = String::from_utf16_lossy(&units);
        Some(text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("  ·  "))
    };
    let hidden = || (field(284)? & STATE_HIDDEN != 0).then_some(field(280)? & STATE_HIDDEN != 0);
    Some(Notice {
        order,
        window: field(4)?,
        id: field(8)?,
        guid: has(HAS_GUID).then(|| Some(u128::from_le_bytes(bytes.get(944..960)?.try_into().ok()?))).flatten(),
        callback: has(HAS_CALLBACK).then(|| field(16)).flatten(),
        icon: has(HAS_ICON).then(|| field(20)).flatten(),
        tip: has(HAS_TIP).then(tip).flatten(),
        hidden: has(HAS_STATE).then(hidden).flatten(),
        version: field(800).unwrap_or(0),
    })
}

/// Un icono. `P` es su imagen ya convertida.
#[derive(Clone, Debug)]
pub struct Item<P> {
    pub window: u32,
    pub id: u32,
    guid: Option<u128>,
    pub callback: u32,
    pub version: u32,
    pub tip: String,
    pub picture: Option<P>,
    /// Cambia con cada imagen nueva.
    pub stamp: u32,
    hidden: bool,
}

impl<P> Item<P> {
    pub fn visible(&self) -> bool {
        !self.hidden && self.picture.is_some()
    }
}

/// Pone al día la lista. Devuelve `true` si cambió algo que se ve.
pub fn apply<P>(items: &mut Vec<Item<P>>, n: Notice, convert: impl FnOnce(u32) -> Option<P>) -> bool {
    let found = items.iter().position(|i| match (i.guid, n.guid) {
        (Some(a), Some(b)) => a == b,
        _ => i.window == n.window && i.id == n.id,
    });
    if n.order == Order::Delete {
        return found.map(|i| items.remove(i)).is_some_and(|i| i.visible());
    }
    let i = match found {
        Some(i) => i,
        // Un programa que solo avisa de cambios también tiene icono: se anota con lo que diga.
        None if n.order == Order::Version || (n.icon.is_none() && n.callback.is_none()) => return false,
        None => {
            items.push(Item { window: n.window, id: n.id, guid: n.guid, callback: 0, version: 0, tip: String::new(), picture: None, stamp: 0, hidden: false });
            items.len() - 1
        }
    };
    let item = &mut items[i];
    if n.order == Order::Version {
        item.version = n.version;
        return false;
    }
    let before = (item.visible(), item.stamp, item.tip.clone());
    if n.order == Order::Add {
        item.version = 0;
    }
    (item.window, item.id) = (n.window, n.id);
    item.callback = n.callback.unwrap_or(item.callback);
    item.hidden = n.hidden.unwrap_or(item.hidden);
    if let Some(tip) = n.tip {
        item.tip = tip;
    }
    if let Some(icon) = n.icon {
        item.picture = convert(icon);
        item.stamp = item.stamp.wrapping_add(1);
    }
    before != (item.visible(), item.stamp, item.tip.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(order: u32, window: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 8 + 956];
        let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0, SIGNATURE);
        put(4, order);
        put(8, 956);
        put(12, window);
        put(16, 7);
        put(20, flags);
        put(24, 0x8001);
        put(28, 99);
        put(808, 4);
        for (i, c) in tip.encode_utf16().enumerate() {
            b[32 + i * 2..34 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        b
    }

    #[test]
    fn an_icon_is_added_updated_and_removed() {
        let mut items = Vec::new();
        assert!(apply(&mut items, parse(&message(0, 5, 7, "Steam\r\nEn línea")).unwrap(), Some));
        assert_eq!((items[0].tip.as_str(), items[0].callback, items[0].picture), ("Steam  ·  En línea", 0x8001, Some(99)));
        assert!(!apply(&mut items, parse(&message(4, 5, 0, "")).unwrap(), Some));
        assert_eq!(items[0].version, 4);
        assert!(!apply(&mut items, parse(&message(1, 5, HAS_TIP, "Steam\r\nEn línea")).unwrap(), Some));
        assert!(apply(&mut items, parse(&message(1, 5, HAS_TIP, "Otro")).unwrap(), Some));
        assert!(!apply(&mut items, parse(&message(2, 6, 0, "")).unwrap(), Some));
        assert!(apply(&mut items, parse(&message(2, 5, 0, "")).unwrap(), Some));
        assert!(items.is_empty());
    }

    #[test]
    fn the_guid_identifies_the_icon_after_a_restart() {
        let mut items: Vec<Item<u32>> = Vec::new();
        let mut m = message(0, 5, 7 | HAS_GUID, "a");
        m[944..960].copy_from_slice(&42u128.to_le_bytes());
        apply(&mut items, parse(&m).unwrap(), Some);
        m[12] = 9;
        apply(&mut items, parse(&m).unwrap(), Some);
        assert_eq!((items.len(), items[0].window), (1, 9));
    }

    #[test]
    fn hidden_icons_and_strange_blocks() {
        let mut m = message(0, 5, 7 | HAS_STATE, "a");
        (m[288], m[292]) = (1, 1);
        let mut items = Vec::new();
        assert!(!apply(&mut items, parse(&m).unwrap(), Some) || !items[0].visible());
        assert_eq!(parse(&m[..20]), None);
        assert_eq!(parse(b"hola"), None);
    }
}
