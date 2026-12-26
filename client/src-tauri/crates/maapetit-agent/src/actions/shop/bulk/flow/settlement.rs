use super::*;

impl<H: Host> Shop<'_, H> {
    pub(super) fn submit(&mut self, k: Item, prepared: Prepared, label: &str) -> Result {
        self.host.check()?;
        self.host.click(prepared.buy, 250)?;
        let deadline = self.host.now() + Duration::from_secs(5);
        let mut closed = None;
        loop {
            let frame = self.checked(false)?;
            if self.reward(&frame)? {
                return self.host.check();
            }
            let f = frame.pixels();
            let modal = f.modal();
            let now = self.host.now();
            if let Some(m) = modal {
                closed = None;
                if forbidden(&frame)? || now >= deadline {
                    self.host.click(m.cancel(), 350)?;
                    return Err(Stop::Rejected);
                }
            } else {
                let dialog = f.unexpected();
                if dialog.is_some() || forbidden(&frame)? {
                    if let Some(Dialog::Pair(p)) = dialog {
                        self.host.click(p, 350)?
                    }
                    return Err(Stop::Rejected);
                }
                let since = *closed.get_or_insert(now);
                if now >= deadline || now - since >= Duration::from_millis(2200) {
                    break;
                }
            }
            self.host.sleep(180)?;
        }
        self.host.check()?;
        if let Some(before) = prepared.before {
            self.host
                .log(&format!("{label}未见结算，核对购买前库存 {before}。"));
        } else {
            self.host.log(&format!(
                "{label}未读到购买前库存，仅等待延迟结算，不补买。"
            ));
        }
        if self.inspect(k, prepared.before)? {
            return Ok(());
        }
        self.host
            .log("未能确认增加 10 份，本轮未计入，停止且不补买。");
        Err(Stop::Reward)
    }

    // Reopen at most once for inspection. Only two consecutive reads of
    // exactly +10 or a late reward can resolve the outstanding submission.
    fn inspect(&mut self, k: Item, before: Option<u32>) -> Result<bool> {
        let deadline = self.host.now() + Duration::from_secs(6);
        let mut opened = false;
        let mut previous = None;
        let mut matches = 0;
        while self.host.now() < deadline {
            self.host.sleep(160)?;
            let frame = self.host.capture()?;
            if self.reward(&frame)? {
                self.host.log("检测到延迟的获得物品画面，按正常结算处理。");
                return Ok(true);
            }
            let f = frame.pixels();
            let modal = f.modal();
            if !opened {
                if modal.is_some() || f.unexpected().is_some() {
                    self.cancel(&f)?;
                    return Ok(false);
                }
                if before.is_none() {
                    continue;
                }
                let current = self.icons.card(&f, k).filter(|c| !c.dim).map(|c| c.center);
                if let (Some(a), Some(b)) = (previous, current) {
                    if nearby(a, b) {
                        self.host.click(b, 320)?;
                        opened = true
                    }
                }
                previous = current;
                continue;
            }
            let Some(m) = modal else {
                matches = 0;
                if f.unexpected().is_some() {
                    break;
                }
                continue;
            };
            let Some(before) = before else { break };
            let verified = self.verify(&frame, m, k)?;
            self.host.check()?;
            let after = match verified {
                Err(reason) => {
                    self.host
                        .log(&format!("库存复核弹窗校验失败（{reason}）。"));
                    break;
                }
                Ok(Verified {
                    before: Some(n), ..
                }) => Some(n),
                Ok(_) => m.stock(&frame.read_at(Anchor::Auto, m.bag())?),
            };
            self.host.check()?;
            if after == Some(before + 10) {
                matches += 1;
                if matches >= 2 {
                    self.host.click(m.cancel(), 180)?;
                    self.host.log(&format!(
                        "库存复核通过：{before} → {}，计入 1 次，不重复购买。",
                        before + 10
                    ));
                    return Ok(true);
                }
            } else {
                matches = 0;
                if let Some(n) = after.filter(|n| !(before..=before + 10).contains(n)) {
                    self.host
                        .log(&format!("库存变化异常：{before} → {n}，预期增加 10 份。"));
                    break;
                }
            }
        }
        if opened {
            let current = self.host.capture()?;
            self.cancel(&current.pixels())?;
        }
        Ok(false)
    }
    pub(super) fn wait_return(&mut self, k: Item, last: bool) -> Result<Option<Hint>> {
        let deadline = self.host.now() + Duration::from_secs(6);
        let (mut stable, mut clicks, mut shop_frames) = (0, 0, 0);
        let mut previous = None;
        while self.host.now() < deadline {
            let frame = self.host.capture()?;
            self.host.check()?;
            let f = frame.pixels();
            if self.reward(&frame)? {
                stable = 0;
                shop_frames = 0;
                if clicks >= 5 {
                    return Err(Stop::Return);
                }
                clicks += 1;
                self.host
                    .click(DISMISS, if clicks == 1 { 160 } else { 320 })?;
                continue;
            }
            if f.modal().is_some() || f.unexpected().is_some() {
                stable = 0;
                shop_frames = 0;
            } else if let Some(card) = self.icons.card(&f, k).filter(|c| !c.dim) {
                shop_frames = 0;
                if !previous.is_some_and(|p| nearby(p, card.center)) {
                    stable = 0
                }
                previous = Some(card.center);
                stable += 1;
                if stable >= if clicks > 0 { 2 } else { 3 } {
                    return Ok(Some(Hint {
                        card,
                        patch: Hint::crop(&f, card.center),
                        time: self.host.now(),
                    }));
                }
            } else {
                stable = 0;
                shop_frames = if self.in_shop(&frame)? {
                    shop_frames + 1
                } else {
                    0
                };
                if shop_frames >= if last { 2 } else { 4 } {
                    return Ok(None);
                }
            }
            self.host.sleep(55)?;
        }
        Err(Stop::Return)
    }
}
