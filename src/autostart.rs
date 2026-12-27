//! One visible Task Scheduler logon task per Windows account. Only an explicit
//! Settings action may change it. Never run commands from the profile or CLI.
use crate::config::StartupLevel as Level;
use anyhow::{bail, ensure, Context, Result};
use std::{env, path::PathBuf, sync::mpsc};
use windows::{
    core::{w, Interface, Owned, BSTR, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Security::{Authorization::ConvertSidToStringSidW, *},
        System::{Com::*, TaskScheduler::*, Threading::*, Variant::VARIANT},
        UI::{
            Shell::{
                IsUserAnAdmin, ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
                SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
};

pub const LOGON: &str = "--autostart";
pub const CONFIGURE: &str = "--configure-autostart";
const SOURCE: &str = "NingMeng123.StarDesk.Logon";

fn account_sid() -> Result<String> {
    #[repr(C)]
    struct TokenUserBuffer {
        user: TOKEN_USER,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    unsafe {
        let mut handle = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle)?;
        let token = Owned::new(handle);
        let mut buffer = std::mem::MaybeUninit::<TokenUserBuffer>::uninit();
        let mut len = 0;
        GetTokenInformation(
            *token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of::<TokenUserBuffer>() as u32,
            &mut len,
        )?;
        // The SID points into the buffer, so do not move it before conversion.
        let mut text = PWSTR::null();
        ConvertSidToStringSidW((*buffer.as_ptr()).user.User.Sid, &mut text)?;
        let result = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(result?)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub active: Option<Level>,
    pub moved: bool,
}

struct Schedule {
    service: ITaskService,
    folder: ITaskFolder,
    name: BSTR,
    user: String,
    exe: PathBuf,
}

impl Schedule {
    fn connect() -> Result<Self> {
        let user = account_sid()?;
        let name = if cfg!(test) {
            BSTR::from(format!("StarDesk.Test - {} - {user}", std::process::id()))
        } else {
            BSTR::from(format!("StarDesk - {user}"))
        };
        let service: ITaskService =
            unsafe { CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)? };
        let empty = VARIANT::default();
        unsafe { service.Connect(&empty, &empty, &empty, &empty)? };
        let folder = unsafe { service.GetFolder(&BSTR::from("\\"))? };
        Ok(Self {
            service,
            folder,
            name,
            user,
            exe: env::current_exe()?,
        })
    }

    fn definition(&self, level: Level) -> Result<ITaskDefinition> {
        let user = BSTR::from(self.user.as_str());
        let exe = self.exe.to_str().context("程序路径无效")?;
        let dir = self
            .exe
            .parent()
            .and_then(|p| p.to_str())
            .context("找不到程序目录")?;
        // ExecAction expands environment variables. Never let a variable in a
        // portable installation path redirect an elevated action.
        ensure!(
            exe.matches('%').count() < 2,
            "请将 StarDesk 放到不含环境变量的目录"
        );
        unsafe {
            let task = self.service.NewTask(0)?;
            let info = task.RegistrationInfo()?;
            info.SetAuthor(&BSTR::from("NingMeng123"))?;
            info.SetSource(&BSTR::from(SOURCE))?;
            info.SetDescription(&BSTR::from(
                "登录时启动 StarDesk，恢复桌面组件和壁纸。可在 StarDesk 设置中关闭。",
            ))?;
            let principal = task.Principal()?;
            principal.SetUserId(&user)?;
            principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
            principal.SetRunLevel(match level {
                Level::Highest => TASK_RUNLEVEL_HIGHEST,
                Level::Normal => TASK_RUNLEVEL_LUA,
            })?;
            let settings = task.Settings()?;
            settings.SetDisallowStartIfOnBatteries(VARIANT_FALSE)?;
            settings.SetStopIfGoingOnBatteries(VARIANT_FALSE)?;
            settings.SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW)?;
            settings.SetExecutionTimeLimit(&BSTR::from("PT0S"))?;
            // Windows uses 4–6 for interactive applications. Startup timing
            // comes from the trigger, not from a permanently high CPU priority.
            settings.SetPriority(4)?;
            let trigger: ILogonTrigger = task.Triggers()?.Create(TASK_TRIGGER_LOGON)?.cast()?;
            trigger.SetUserId(&user)?;
            trigger.SetDelay(&BSTR::from("PT0S"))?;
            let action: IExecAction = task.Actions()?.Create(TASK_ACTION_EXEC)?.cast()?;
            action.SetPath(&BSTR::from(exe))?;
            action.SetWorkingDirectory(&BSTR::from(dir))?;
            action.SetArguments(&BSTR::from(LOGON))?;
            Ok(task)
        }
    }

    fn existing(&self) -> Result<Option<IRegisteredTask>> {
        let task = match unsafe { self.folder.GetTask(&self.name) } {
            Ok(task) => task,
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut source = BSTR::new();
        unsafe { task.Definition()?.RegistrationInfo()?.Source(&mut source)? };
        ensure!(source == SOURCE, "同名计划任务由其他程序创建，已保留原任务");
        Ok(Some(task))
    }

    fn read(&self) -> Result<Status> {
        let Some(task) = self.existing()? else {
            return Ok(Status::default());
        };
        unsafe {
            let def = task.Definition()?;
            let mut level = TASK_RUNLEVEL_LUA;
            def.Principal()?.RunLevel(&mut level)?;
            let mut enabled = VARIANT_FALSE;
            def.Triggers()?.get_Item(1)?.Enabled(&mut enabled)?;
            if !task.Enabled()?.as_bool() || !enabled.as_bool() {
                return Ok(Status::default());
            }
            let action: IExecAction = def.Actions()?.get_Item(1)?.cast()?;
            let mut file = BSTR::new();
            let mut args = BSTR::new();
            action.Path(&mut file)?;
            action.Arguments(&mut args)?;
            let moved = !file
                .to_string()
                .eq_ignore_ascii_case(&self.exe.to_string_lossy())
                || args != LOGON;
            Ok(Status {
                active: Some(if level == TASK_RUNLEVEL_HIGHEST {
                    Level::Highest
                } else {
                    Level::Normal
                }),
                moved,
            })
        }
    }

    fn write(&self, desired: Option<Level>) -> Result<()> {
        let present = self.existing()?.is_some();
        if let Some(level) = desired {
            let def = self.definition(level)?;
            let empty = VARIANT::default();
            let mut flags = if present {
                TASK_UPDATE.0
            } else {
                TASK_CREATE.0
            };
            let security = if level == Level::Highest {
                // The normal settings window must be able to read the task
                // registered by the elevated helper. Reserve writes for admins.
                flags |= TASK_DONT_ADD_PRINCIPAL_ACE.0;
                let acl = format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;{})", self.user);
                VARIANT::from(acl.as_str())
            } else {
                VARIANT::default()
            };
            #[cfg(test)]
            let flags = flags | TASK_DISABLE.0;
            unsafe {
                self.folder.RegisterTaskDefinition(
                    &self.name,
                    &def,
                    flags,
                    &VARIANT::from(self.user.as_str()),
                    &empty,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &security,
                )?;
            }
        } else if present {
            unsafe { self.folder.DeleteTask(&self.name, 0)? };
        }
        Ok(())
    }
}

// Limit the elevated invocation to a fixed action on this executable and
// the initiating account. No arbitrary program, task name, or XML is accepted.
fn change_name(level: Option<Level>) -> &'static str {
    match level {
        Some(Level::Highest) => "highest",
        Some(Level::Normal) => "normal",
        None => "off",
    }
}

fn with_scheduler<T>(f: impl FnOnce(&Schedule) -> Result<T>) -> Result<T> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let result = Schedule::connect()
        .context("无法连接 Windows 任务计划程序")
        .and_then(|s| f(&s));
    unsafe { CoUninitialize() };
    result
}

pub fn configure(args: &[String]) -> i32 {
    let [action, caller] = args else { return 1 };
    let desired = match action.as_str() {
        "highest" => Some(Level::Highest),
        "normal" => Some(Level::Normal),
        "off" => None,
        _ => return 1,
    };
    with_scheduler(|s| {
        if s.user != *caller {
            return Ok(2);
        }
        ensure!(unsafe { IsUserAnAdmin().as_bool() });
        s.write(desired)?;
        Ok(0)
    })
    .unwrap_or(1)
}

fn request_consent(owner: HWND, s: &Schedule, desired: Option<Level>) -> Result<()> {
    let exe = HSTRING::from(s.exe.as_os_str());
    let args = HSTRING::from(format!("{CONFIGURE} {} {}", change_name(desired), s.user));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd: owner,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                bail!("已取消授权，开机自启动设置未变");
            }
            return Err(e).context("未能请求管理员授权");
        }
        let process = info.hProcess;
        ensure!(!process.is_invalid(), "未能获取 Windows 授权结果");
        let child = Owned::new(process);
        ensure!(
            WaitForSingleObject(*child, INFINITE) == WAIT_OBJECT_0,
            "无法确认授权结果"
        );
        let mut code = 0;
        GetExitCodeProcess(*child, &mut code)?;
        match code {
            0 => Ok(()),
            2 => bail!("授权账户与登录账户不同，请选择普通权限"),
            _ => bail!("无法更改开机自启动，请检查任务计划程序和账户权限"),
        }
    }
}

#[derive(Debug, Copy, Clone)]
pub enum Request {
    Check,
    Change(Option<Level>),
}

fn execute(owner: usize, request: Request) -> Result<Status> {
    with_scheduler(|s| {
        let Request::Change(desired) = request else {
            return s.read();
        };
        let elevated = unsafe { IsUserAnAdmin().as_bool() };
        if !elevated && desired == Some(Level::Highest) {
            request_consent(HWND(owner as _), s, desired)?;
        } else if let Err(err) = s.write(desired) {
            // Updating/removing an existing elevated task may require UAC too.
            if !elevated
                && err
                    .downcast_ref::<windows::core::Error>()
                    .is_some_and(|e| e.code() == E_ACCESSDENIED)
            {
                request_consent(HWND(owner as _), s, desired)?;
            } else {
                return Err(err).context("无法更改开机自启动");
            }
        }
        let status = s.read()?;
        ensure!(
            status.active == desired && !status.moved,
            "启动任务未生效，请重新打开设置检查"
        );
        Ok(status)
    })
}

#[derive(Default)]
pub struct Controller {
    pub status: Status,
    pub failed: bool,
    pending: Option<(Request, mpsc::Receiver<Result<Status>>)>,
}

impl Controller {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn description(&self, preferred: Level) -> &'static str {
        if let Some((request, _)) = &self.pending {
            return match request {
                Request::Check => "正在读取启动任务…",
                Request::Change(_) => "正在更新启动任务，请按 Windows 提示确认…",
            };
        }
        if self.failed {
            "未能读取启动任务，点击重试"
        } else if self.status.moved {
            "启动路径已变更，请关闭后重新开启"
        } else if self.status.active.is_none() && preferred == Level::Highest {
            "登录即启动到托盘，请确保他人无法修改程序文件"
        } else {
            "登录后立即启动，自动收起到托盘"
        }
    }

    pub fn begin(&mut self, owner: HWND, request: Request) {
        if self.busy() {
            return;
        }
        let hwnd = owner.0 as usize;
        let (tx, rx) = mpsc::channel();
        self.pending = Some((request, rx));
        std::thread::spawn(move || {
            // UI tests never modify a real task or request UAC.
            let result = if cfg!(test) && matches!(request, Request::Change(_)) {
                Err(anyhow::anyhow!("测试模式禁止修改登录任务"))
            } else {
                execute(hwnd, request)
            };
            if tx.send(result).is_ok() {
                crate::wake(hwnd);
            }
        });
    }

    pub fn collect(&mut self) -> Option<Result<Request>> {
        let (request, rx) = self.pending.as_ref()?;
        let request = *request;
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("启动设置更新中断")),
            Ok(result) => result,
        };
        self.pending = None;
        self.failed = matches!(request, Request::Check) && result.is_err();
        Some(result.map(|status| {
            self.status = status;
            request
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn old_profiles_prefer_highest_and_never_create_a_task() {
        let old: Config = serde_json::from_str(r#"{"tray":true}"#).unwrap();
        assert_eq!(old.startup_level, Level::Highest);
        assert_eq!(Controller::default().status.active, None);
        assert_eq!(configure(&["highest".into()]), 1);
        assert_eq!(configure(&["other".into(), "wrong".into()]), 1);
        assert_eq!(
            configure(&["normal".into(), "user".into(), "path".into()]),
            1
        );
    }

    #[test]
    fn cancelled_update_keeps_the_previous_state() {
        let (tx, rx) = mpsc::channel();
        let previous = Status {
            active: Some(Level::Normal),
            moved: false,
        };
        let mut state = Controller {
            status: previous,
            pending: Some((Request::Change(Some(Level::Highest)), rx)),
            failed: false,
        };
        assert!(state.collect().is_none());
        tx.send(Err(anyhow::anyhow!("已取消授权"))).unwrap();
        assert!(state.collect().unwrap().is_err());
        assert_eq!(state.status, previous);
        assert!(!state.busy() && !state.failed);
    }

    #[test]
    #[ignore = "requires the Windows Task Scheduler service, no registration"]
    fn autostart_definition() -> Result<()> {
        with_scheduler(|s| unsafe {
            ensure!(s.user.starts_with("S-1-"));
            for (level, expected) in [
                (Level::Highest, TASK_RUNLEVEL_HIGHEST),
                (Level::Normal, TASK_RUNLEVEL_LUA),
            ] {
                let mut copy = Schedule::connect()?;
                copy.exe = PathBuf::from(r"D:\Portable Apps\柠檬 & 星光\StarDesk.exe");
                let task = copy.definition(level)?;
                let mut run = TASK_RUNLEVEL_LUA;
                let mut logon = TASK_LOGON_NONE;
                task.Principal()?.RunLevel(&mut run)?;
                task.Principal()?.LogonType(&mut logon)?;
                ensure!(run == expected && logon == TASK_LOGON_INTERACTIVE_TOKEN);
                // The COM UserId getter may resolve a SID to a display name.
                // Check both bindings as serialized by Task Scheduler instead.
                let mut xml = BSTR::new();
                task.XmlText(&mut xml)?;
                let binding = format!("<UserId>{}</UserId>", s.user);
                ensure!(xml.to_string().matches(&binding).count() == 2);
                let mut delay = BSTR::new();
                let trigger: ILogonTrigger = task.Triggers()?.get_Item(1)?.cast()?;
                trigger.Delay(&mut delay)?;
                ensure!(delay == "PT0S");
                let action: IExecAction = task.Actions()?.get_Item(1)?.cast()?;
                let mut path = BSTR::new();
                let mut args = BSTR::new();
                let mut dir = BSTR::new();
                action.Path(&mut path)?;
                action.Arguments(&mut args)?;
                action.WorkingDirectory(&mut dir)?;
                ensure!(path == copy.exe.to_str().unwrap() && args == LOGON);
                ensure!(dir == copy.exe.parent().unwrap().to_str().unwrap());
                let mut stop = VARIANT_TRUE;
                let mut disallow = VARIANT_TRUE;
                let mut limit = BSTR::new();
                task.Settings()?.StopIfGoingOnBatteries(&mut stop)?;
                task.Settings()?.DisallowStartIfOnBatteries(&mut disallow)?;
                task.Settings()?.ExecutionTimeLimit(&mut limit)?;
                ensure!(!stop.as_bool() && !disallow.as_bool() && limit == "PT0S");
            }
            Ok(())
        })
    }

    #[test]
    #[ignore = "registers and deletes a temporary disabled ordinary task for this account"]
    fn autostart_disabled_task_roundtrip() -> Result<()> {
        with_scheduler(|s| {
            ensure!(s.existing()?.is_none());
            s.write(Some(Level::Normal))?;
            let result = (|| -> Result<()> {
                let task = s.existing()?.context("temporary task missing")?;
                ensure!(!unsafe { task.Enabled()? }.as_bool());
                ensure!(s.read()? == Status::default());
                s.write(Some(Level::Normal))?;
                ensure!(s.existing()?.is_some());
                Ok(())
            })();
            s.write(None)?;
            ensure!(s.existing()?.is_none());
            result
        })
    }
}
