//! The evaluator: walks the forms the reader produced.
//!
//! Names are looked up where a function was written, not where it is
//! called (lexical scope), and functions share one namespace with
//! everything else. A call in tail position reuses the caller's frame, so
//! a loop written as recursion runs in constant space.
//!
//! The names a program defines are its module's. A file that starts with
//! `(module name :export (...))` is a module of its own, and other code
//! reaches what it exports as `name/thing`; a file with no `module` form
//! is part of the module that loads it, and the host's programs start in
//! `user`. The functions of the language and of the host are `core`'s,
//! which every module sees, and in which a module can put names of its own
//! in place of them for itself alone. A function goes on looking names up
//! in the module it was written in, whoever calls it.

use crate::reader;
use crate::value::{Arity, Error, ErrorKind, Form, Native, Pair, Result, Symbol, Value};
use std::any::Any;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A module, by where it is in [`Interp::modules`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModuleId(usize);

/// The module the host's programs start in.
const USER: ModuleId = ModuleId(0);

/// The names of a module, and what it shows of them to others.
struct Module {
    name: Symbol,
    /// The file that declared it, as the host named it; `None` for `user`
    /// and for one declared where the host named no file.
    origin: Option<Rc<str>>,
    defs: HashMap<Symbol, Value>,
    /// What others may reach as `name/thing`.
    exports: HashSet<Symbol>,
    /// Other modules by the names `import :as` gave them here.
    aliases: HashMap<Symbol, ModuleId>,
    /// Names `import :only` brought in, and whose they are.
    imported: HashMap<Symbol, (ModuleId, Symbol)>,
}

impl Module {
    fn new(name: Symbol, origin: Option<Rc<str>>) -> Self {
        Self {
            name,
            origin,
            defs: HashMap::new(),
            exports: HashSet::new(),
            aliases: HashMap::new(),
            imported: HashMap::new(),
        }
    }
}

/// What a file's `module` form says of the module, read without running
/// anything.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub name: Symbol,
    pub description: Option<String>,
    /// The version of the host it needs, as `">=0.3.0"`.
    pub med: Option<String>,
    /// Other programs it needs, written as the host's `use` takes them.
    pub requires: Vec<String>,
    pub exports: Vec<Symbol>,
}

impl Header {
    /// What `(module ...)` says, given what follows `module`.
    fn parse(args: &Value) -> Result<Self> {
        let mut parts = args.iter();
        let name = name_of(parts.next(), "module")?;
        if matches!(&*name.name(), "user" | "core") || name.name().contains('/') {
            return Err(Error::syntax(format!(
                "module: {} is no name for a module",
                name.name()
            )));
        }
        let mut header = Self {
            name,
            description: None,
            med: None,
            requires: Vec::new(),
            exports: Vec::new(),
        };
        while let Some(option) = parts.next() {
            let Value::Keyword(option) = option else {
                return Err(Error::syntax(format!(
                    "module: expected an option such as :export, got {option}"
                )));
            };
            let value = required(
                parts.next(),
                "module",
                &format!("a value for :{}", option.name()),
            )?;
            let text = |value: &Value| {
                value.as_str().map(str::to_string).map_err(|_| {
                    Error::syntax(format!("module: :{} is text, not {value}", option.name()))
                })
            };
            match &*option.name() {
                "export" => {
                    for name in value.iter() {
                        header.exports.push(name_of(Some(name), "module :export")?);
                    }
                }
                "description" => header.description = Some(text(value)?),
                "med" => header.med = Some(text(value)?),
                "requires" => {
                    for required in value.iter() {
                        header
                            .requires
                            .push(required.as_str().map(str::to_string).map_err(|_| {
                                Error::syntax(format!(
                                    "module: :requires is a list of text, not {value}"
                                ))
                            })?);
                    }
                }
                other => {
                    return Err(Error::syntax(format!(
                        "module: :{other} is not an option (export description requires med)"
                    )));
                }
            }
        }
        Ok(header)
    }

    /// What the `module` form `source` starts with says, if it starts with
    /// one. Nothing in `source` is run, and only that form is read.
    pub fn read(source: &str) -> Result<Option<Self>> {
        match reader::read_first(source)? {
            Some(Value::Pair(pair)) if matches!(&pair.car, Value::Symbol(head) if head.form() == Some(Form::Module)) => {
                Self::parse(&pair.cdr).map(Some)
            }
            _ => Ok(None),
        }
    }
}

/// Whose a name written `module/name` is.
#[derive(Clone, Copy)]
enum Owner {
    Core,
    Module(ModuleId),
}

/// The names of one function call or `let`.
pub(crate) struct Scope {
    vars: RefCell<Vec<(Symbol, Value)>>,
    parent: Env,
    /// The module of the code the scope is for.
    module: ModuleId,
}

/// Where names are looked up: a chain of scopes, then the globals.
pub(crate) type Env = Option<Rc<Scope>>;

impl Scope {
    fn new(parent: &Env, module: ModuleId) -> Rc<Scope> {
        Rc::new(Scope {
            vars: RefCell::new(Vec::new()),
            parent: parent.clone(),
            module,
        })
    }

    fn define(&self, name: Symbol, value: Value) {
        let mut vars = self.vars.borrow_mut();
        match vars.iter_mut().find(|(known, _)| *known == name) {
            Some(slot) => slot.1 = value,
            None => vars.push((name, value)),
        }
    }

    fn get(&self, name: Symbol) -> Option<Value> {
        let vars = self.vars.borrow();
        let (_, value) = vars.iter().find(|(known, _)| *known == name)?;
        Some(value.clone())
    }
}

/// A function written in the language, with the scope it was written in.
#[derive(Clone)]
pub struct Lambda {
    name: Option<Symbol>,
    params: Vec<Symbol>,
    /// The name the arguments past `params` go by, as a list.
    rest: Option<Symbol>,
    /// The forms of the body.
    body: Value,
    env: Env,
    /// The module it was written in, where it looks names up, and its
    /// name: the function may outlive the interpreter it was made in, and
    /// be called by another where the module is elsewhere, or not at all.
    module: ModuleId,
    module_name: Symbol,
}

impl Lambda {
    pub fn name(&self) -> Option<Symbol> {
        self.name
    }

    pub fn arity(&self) -> Arity {
        match self.rest {
            Some(_) => Arity::at_least(self.params.len()),
            None => Arity::exactly(self.params.len()),
        }
    }

    /// A scope with the parameters bound to `args`, of which there are
    /// `count`.
    fn bind(
        &self,
        mut args: impl Iterator<Item = Value>,
        count: usize,
        module: ModuleId,
    ) -> Result<Rc<Scope>> {
        let arity = self.arity();
        if !arity.allows(count) {
            // Only now the name: it is looked up in the symbol table.
            let name = self.name.map(Symbol::name);
            return Err(arity.mismatch(name.as_deref().unwrap_or("fn"), count));
        }

        let mut vars = Vec::with_capacity(self.params.len() + usize::from(self.rest.is_some()));
        vars.extend(self.params.iter().copied().zip(&mut args));
        if let Some(rest) = self.rest {
            vars.push((rest, Value::list(args)));
        }
        Ok(Rc::new(Scope {
            vars: RefCell::new(vars),
            parent: self.env.clone(),
            module,
        }))
    }
}

/// What a function of the host is handed besides its arguments.
pub struct Call<'a> {
    pub interp: &'a mut Interp,
    /// Whatever the host passed to [`Interp::eval_str`] or [`Interp::call`].
    pub host: &'a mut dyn Any,
}

impl Call<'_> {
    /// The host, which the function knows the type of.
    pub fn host<T: Any>(&mut self) -> Result<&mut T> {
        self.host.downcast_mut::<T>().ok_or_else(|| {
            Error::new(
                ErrorKind::Type,
                format!("there is no {} here", std::any::type_name::<T>()),
            )
        })
    }

    /// Call a function the program passed in.
    pub fn apply(&mut self, function: &Value, args: &[Value]) -> Result<Value> {
        self.interp.apply(function, args, self.host)
    }
}

/// What evaluating one form came to.
enum Step {
    Done(Value),
    /// The value is that of another form: evaluate it in place of this one.
    Tail(Value, Env),
}

/// An interpreter: the modules and their names, and limits on how long a
/// program runs.
pub struct Interp {
    /// `core`: the language's functions and the host's.
    globals: HashMap<Symbol, Value>,
    /// `user` first.
    modules: Vec<Module>,
    by_name: HashMap<Symbol, ModuleId>,
    /// The module of the forms at the top level being evaluated, and of a
    /// function of the host while it runs: its caller's.
    current: ModuleId,
    step_limit: Option<u64>,
    steps: u64,
    max_depth: usize,
    depth: usize,
    /// What the host does when `import`, or a function made by another
    /// interpreter, names a module there is not yet.
    module_loader: Option<ModuleLoader>,
    /// Emptied lists of arguments, to fill again: one is taken for each
    /// call being evaluated, and given back after, so there are never
    /// more than calls nest.
    spare: Vec<Vec<Value>>,
}

/// A function of the host that may load the module `import` names, or a
/// function kept from an interpreter run before was written in, when there
/// is none of that name yet: as a plugin put off until it is needed is.
/// What goes wrong in it is the `import`'s error, or the call's.
pub type ModuleLoader = fn(&mut Call<'_>, Symbol) -> Result<()>;

impl Default for Interp {
    fn default() -> Self {
        Self::new()
    }
}

impl Interp {
    /// An interpreter with the built-in functions defined.
    pub fn new() -> Self {
        let user = Symbol::new("user");
        let mut interp = Self {
            globals: HashMap::new(),
            modules: vec![Module::new(user, None)],
            by_name: HashMap::from([(user, USER)]),
            current: USER,
            step_limit: None,
            steps: 0,
            max_depth: 400,
            depth: 0,
            module_loader: None,
            spare: Vec::new(),
        };
        crate::builtins::install(&mut interp);
        interp
    }

    /// Stop a program after this many steps, a step being one form
    /// evaluated or one turn of a loop. Counted from each [`Interp::eval`],
    /// [`Interp::eval_str`] or [`Interp::call`] by the host.
    pub fn set_step_limit(&mut self, limit: Option<u64>) {
        self.step_limit = limit;
    }

    /// The steps the program the host started last has taken so far,
    /// counted as for [`Interp::set_step_limit`]: after a call returns,
    /// what that call cost.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// What to do when `import`, or a function made by another
    /// interpreter, names a module there is not yet.
    pub fn set_module_loader(&mut self, loader: Option<ModuleLoader>) {
        self.module_loader = loader;
    }

    /// How deep calls that are not in tail position may nest. Each level
    /// takes room on the stack of the thread, which is what this protects.
    pub fn set_max_depth(&mut self, depth: usize) {
        self.max_depth = depth;
    }

    /// Bind a name in `core`, for every module to see.
    pub fn define(&mut self, name: &str, value: Value) {
        self.globals.insert(Symbol::new(name), value);
    }

    /// The value of a name as the host's programs see it: `user`'s, or
    /// else `core`'s.
    pub fn global(&self, name: &str) -> Option<&Value> {
        let name = Symbol::new(name);
        self.modules[USER.0]
            .defs
            .get(&name)
            .or_else(|| self.globals.get(&name))
    }

    /// The module of the code running: while a function of the host
    /// runs, that of the code that called it.
    pub fn current_module(&self) -> Symbol {
        self.modules[self.current.0].name
    }

    /// Define a function of the host.
    pub fn define_native(
        &mut self,
        name: &str,
        arity: impl Into<Arity>,
        run: impl Fn(&mut Call<'_>, &[Value]) -> Result<Value> + 'static,
    ) {
        let native = Native {
            name: name.into(),
            arity: arity.into(),
            run: Box::new(run),
        };
        self.define(name, Value::Native(Rc::new(native)));
    }

    /// Evaluate every form in `source`, giving the value of the last.
    /// `host` is what the host's functions will find in [`Call::host`];
    /// pass `&mut ()` when they need nothing.
    pub fn eval_str(&mut self, source: &str, host: &mut dyn Any) -> Result<Value> {
        self.eval_file(source, None, host)
    }

    /// [`Interp::eval_str`] for the text of a file, named `origin`. A
    /// module that file declares can be declared again by it, when it is
    /// run again, and by no other.
    pub fn eval_file(
        &mut self,
        source: &str,
        origin: Option<&str>,
        host: &mut dyn Any,
    ) -> Result<Value> {
        let forms = reader::read_spanned(source)?;
        self.begin();
        let before = self.current;
        let result = self.eval_forms(&forms, origin, host);
        self.current = before;
        result
    }

    /// [`Interp::eval_file`] in `user`, whatever code asks: for a program
    /// that declares no module and is not to join the one that runs it.
    pub fn eval_user_file(
        &mut self,
        source: &str,
        origin: Option<&str>,
        host: &mut dyn Any,
    ) -> Result<Value> {
        let before = std::mem::replace(&mut self.current, USER);
        let result = self.eval_file(source, origin, host);
        self.current = before;
        result
    }

    /// The names of the modules there are, `user` first.
    pub fn module_names(&self) -> Vec<Symbol> {
        self.modules.iter().map(|module| module.name).collect()
    }

    /// What a module exports, sorted by name; `None` if there is no
    /// module of that name.
    pub fn module_exports(&self, name: Symbol) -> Option<Vec<Symbol>> {
        let id = self.by_name.get(&name)?;
        let mut exports: Vec<Symbol> = self.modules[id.0].exports.iter().copied().collect();
        exports.sort_by_key(|name| name.name());
        Some(exports)
    }

    fn eval_forms(
        &mut self,
        forms: &[(Value, crate::value::Span)],
        origin: Option<&str>,
        host: &mut dyn Any,
    ) -> Result<Value> {
        let mut value = Value::Nil;
        for (at, (form, span)) in forms.iter().enumerate() {
            let declared = match form {
                Value::Pair(pair)
                    if at == 0
                        && matches!(&pair.car, Value::Symbol(head) if head.form() == Some(Form::Module)) =>
                {
                    Some(self.declare_module(&pair.cdr, origin))
                }
                _ => None,
            };
            value = match declared {
                Some(result) => result,
                None => self.eval_in(form, &None, host),
            }
            .map_err(|error| error.through(Some(*span)))?;
        }
        Ok(value)
    }

    /// Evaluate one form at the top level.
    pub fn eval(&mut self, form: &Value, host: &mut dyn Any) -> Result<Value> {
        self.begin();
        self.eval_in(form, &None, host)
    }

    /// Call a function of the program, such as one it registered as a
    /// handler.
    pub fn call(&mut self, function: &Value, args: &[Value], host: &mut dyn Any) -> Result<Value> {
        self.begin();
        self.apply(function, args, host)
    }

    /// The host is starting a program: it gets a full count of steps.
    /// Not so for a call the host makes from inside one of its functions.
    fn begin(&mut self) {
        if self.depth == 0 {
            self.steps = 0;
        }
    }

    fn tick(&mut self) -> Result<()> {
        self.steps += 1;
        match self.step_limit {
            Some(limit) if self.steps > limit => Err(Error::new(
                ErrorKind::Limit,
                format!("stopped after {limit} steps"),
            )),
            _ => Ok(()),
        }
    }

    /// Have the host load the module `name`, if there is none of that
    /// name yet and the host can: see [`ModuleLoader`].
    fn load_module(&mut self, name: Symbol, host: &mut dyn Any) -> Result<()> {
        if self.by_name.contains_key(&name) {
            return Ok(());
        }
        let Some(loader) = self.module_loader else {
            return Ok(());
        };
        let current = self.current;
        let loaded = loader(&mut Call { interp: self, host }, name);
        self.current = current;
        loaded
    }

    /// [`Interp::module_for`], for a function about to be called: a
    /// function kept from an interpreter run before, whose module is not
    /// loaded yet in this one, has the host load it first.
    fn module_to_call(&mut self, lambda: &Lambda, host: &mut dyn Any) -> Result<ModuleId> {
        if let Ok(module) = self.module_for(lambda) {
            return Ok(module);
        }
        self.load_module(lambda.module_name, host)?;
        self.module_for(lambda)
    }

    /// Where the module `lambda` was written in is now: where it was, or
    /// wherever a module of its name is, for a function made by another
    /// interpreter (one the host ran before a fresh start).
    fn module_for(&self, lambda: &Lambda) -> Result<ModuleId> {
        let there = self.modules.get(lambda.module.0);
        if there.is_some_and(|module| module.name == lambda.module_name) {
            return Ok(lambda.module);
        }
        self.by_name
            .get(&lambda.module_name)
            .copied()
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Unbound,
                    format!(
                        "module {} is not loaded any more",
                        lambda.module_name.name()
                    ),
                )
            })
    }

    /// The module of code evaluated in `env`.
    fn module_of(&self, env: &Env) -> ModuleId {
        env.as_ref().map_or(self.current, |scope| scope.module)
    }

    fn lookup(&self, name: Symbol, env: &Env) -> Result<Value> {
        let mut scope = env.as_ref();
        while let Some(current) = scope {
            if let Some(value) = current.get(name) {
                return Ok(value);
            }
            scope = current.parent.as_ref();
        }
        let here = self.module_of(env);
        let module = &self.modules[here.0];
        if let Some(value) = module.defs.get(&name) {
            return Ok(value.clone());
        }
        if let Some(&(from, original)) = module.imported.get(&name) {
            return self.defined_in(from, original);
        }
        if let Some(value) = self.globals.get(&name) {
            return Ok(value.clone());
        }
        match self.qualified(name, here)? {
            Some((Owner::Core, name)) => self.globals.get(&name).cloned().ok_or_else(|| {
                Error::new(
                    ErrorKind::Unbound,
                    format!("{} is not defined in core", name.name()),
                )
            }),
            Some((Owner::Module(owner), name)) => self.defined_in(owner, name),
            None => Err(Error::new(
                ErrorKind::Unbound,
                format!("{} is not defined", name.name()),
            )),
        }
    }

    /// The value of `name` in the module `owner`.
    fn defined_in(&self, owner: ModuleId, name: Symbol) -> Result<Value> {
        let module = &self.modules[owner.0];
        module.defs.get(&name).cloned().ok_or_else(|| {
            Error::new(
                ErrorKind::Unbound,
                format!("{}/{} is not defined", module.name.name(), name.name()),
            )
        })
    }

    /// Whose `name` is, written `module/name` in the module `here`, and
    /// the name it is there. `None` for a name not written so. Only what a
    /// module exports can be reached, but from the module itself.
    fn qualified(&self, name: Symbol, here: ModuleId) -> Result<Option<(Owner, Symbol)>> {
        let text = name.name();
        let Some((qualifier, rest)) = text.split_once('/') else {
            return Ok(None);
        };
        if qualifier.is_empty() || rest.is_empty() {
            return Ok(None);
        }
        let (qualifier, rest) = (Symbol::new(qualifier), Symbol::new(rest));
        let module = &self.modules[here.0];
        let owner = match module.aliases.get(&qualifier) {
            Some(&owner) => owner,
            None => match self.by_name.get(&qualifier) {
                Some(&owner) => owner,
                None if &*qualifier.name() == "core" => return Ok(Some((Owner::Core, rest))),
                None => {
                    return Err(Error::new(
                        ErrorKind::Unbound,
                        format!("there is no module {} (for {text})", qualifier.name()),
                    ));
                }
            },
        };
        if owner != here && !self.modules[owner.0].exports.contains(&rest) {
            return Err(Error::new(
                ErrorKind::Unbound,
                format!(
                    "{} does not export {}",
                    self.modules[owner.0].name.name(),
                    rest.name()
                ),
            ));
        }
        Ok(Some((Owner::Module(owner), rest)))
    }

    fn define_in(&mut self, env: &Env, name: Symbol, value: Value) -> Result<()> {
        match env {
            Some(scope) => scope.define(name, value),
            None => {
                if let Some((qualifier, _)) = name.name().split_once('/')
                    && !qualifier.is_empty()
                {
                    return Err(Error::syntax(format!(
                        "{} is {qualifier}'s: set! it there, or define a name of your own",
                        name.name()
                    )));
                }
                self.modules[self.current.0].defs.insert(name, value);
            }
        }
        Ok(())
    }

    /// Change the nearest binding of `name`: a local one, or else one of
    /// the module's, one it imported, or one another module exports. The
    /// names of `core` are not for a program to change, only to define
    /// its own in place of.
    fn assign(&mut self, env: &Env, name: Symbol, value: Value) -> Result<()> {
        let mut scope = env.as_ref();
        while let Some(current) = scope {
            if current.get(name).is_some() {
                current.define(name, value);
                return Ok(());
            }
            scope = current.parent.as_ref();
        }
        let here = self.module_of(env);
        let module = &self.modules[here.0];
        let (owner, name) = if module.defs.contains_key(&name) {
            (Owner::Module(here), name)
        } else if let Some(&(from, original)) = module.imported.get(&name) {
            (Owner::Module(from), original)
        } else if self.globals.contains_key(&name) {
            (Owner::Core, name)
        } else {
            match self.qualified(name, here)? {
                Some(found) => found,
                None => {
                    return Err(Error::new(
                        ErrorKind::Unbound,
                        format!("{} is not defined", name.name()),
                    ));
                }
            }
        };
        match owner {
            Owner::Core => Err(Error::new(
                ErrorKind::Raised,
                format!(
                    "{} is core's: (def {} ...) to have one of your own",
                    name.name(),
                    name.name()
                ),
            )),
            Owner::Module(owner) => match self.modules[owner.0].defs.get_mut(&name) {
                Some(slot) => {
                    *slot = value;
                    Ok(())
                }
                None => Err(self.defined_in(owner, name).unwrap_err()),
            },
        }
    }

    /// Start the module that `(module name options...)` declares, `args`
    /// being what follows `module`, in a file named `origin`: the forms
    /// after it are the module's. Its options are data, never evaluated,
    /// so that the host can read them without running the file.
    fn declare_module(&mut self, args: &Value, origin: Option<&str>) -> Result<Value> {
        let Header { name, exports, .. } = Header::parse(args)?;
        let exports: HashSet<Symbol> = exports.into_iter().collect();
        let origin: Option<Rc<str>> = origin.map(Rc::from);
        let id = match self.by_name.get(&name) {
            Some(&id) => {
                let module = &mut self.modules[id.0];
                if module.origin.is_none() || module.origin != origin {
                    let by = module.origin.as_deref().unwrap_or("a program");
                    return Err(Error::new(
                        ErrorKind::Raised,
                        format!("module {} is declared already, by {by}", name.name()),
                    ));
                }
                // Run again: its names stay, what it says of itself is new.
                module.exports.clear();
                module.aliases.clear();
                module.imported.clear();
                id
            }
            None => {
                let id = ModuleId(self.modules.len());
                self.modules.push(Module::new(name, origin));
                self.by_name.insert(name, id);
                id
            }
        };
        self.modules[id.0].exports = exports;
        self.current = id;
        Ok(Value::Symbol(name))
    }

    /// The module `name` names, for `import` and `in-module`.
    fn module_named(&self, name: Symbol, form: &str) -> Result<ModuleId> {
        self.by_name.get(&name).copied().ok_or_else(|| {
            Error::new(
                ErrorKind::Unbound,
                format!("{form}: there is no module {} (is it loaded?)", name.name()),
            )
        })
    }

    /// Run a function of the host for code in `env`: what it evaluates at
    /// the top level (a file it loads) is in that code's module.
    fn run_native(
        &mut self,
        native: &Native,
        args: &[Value],
        env: &Env,
        host: &mut dyn Any,
    ) -> Result<Value> {
        native.arity.check(&native.name, args.len())?;
        let module = self.module_of(env);
        let before = std::mem::replace(&mut self.current, module);
        let mut call = Call { interp: self, host };
        let result = (native.run)(&mut call, args);
        self.current = before;
        result
    }

    fn eval_in(&mut self, form: &Value, env: &Env, host: &mut dyn Any) -> Result<Value> {
        // Only a list takes work, and room on the stack.
        match form {
            Value::Symbol(name) => return self.lookup(*name, env),
            Value::Pair(_) => {}
            other => return Ok(other.clone()),
        }
        if self.depth >= self.max_depth {
            return Err(Error::new(ErrorKind::Limit, "calls nested too deeply"));
        }
        self.depth += 1;
        let value = self.eval_loop(form.clone(), env.clone(), host);
        self.depth -= 1;
        value
    }

    /// Evaluate `form`, then whatever it says its value is that of, and so
    /// on: tail calls go round this loop instead of down the stack.
    fn eval_loop(&mut self, mut form: Value, mut env: Env, host: &mut dyn Any) -> Result<Value> {
        loop {
            self.tick()?;
            let pair = match &form {
                Value::Symbol(name) => return self.lookup(*name, &env),
                Value::Pair(pair) => pair.clone(),
                other => return Ok(other.clone()),
            };
            match self.step(&pair, &env, host) {
                Ok(Step::Done(value)) => return Ok(value),
                Ok(Step::Tail(next, next_env)) => {
                    form = next;
                    env = next_env;
                }
                Err(error) => return Err(error.through(pair.span)),
            }
        }
    }

    fn step(&mut self, pair: &Pair, env: &Env, host: &mut dyn Any) -> Result<Step> {
        if let Value::Symbol(head) = &pair.car
            && let Some(form) = head.form()
        {
            return self.special(form, &pair.cdr, env, host);
        }

        let function = self.eval_in(&pair.car, env, host)?;
        // A list that is lost to an error is not given back: another is
        // made when one is wanted.
        let mut args = self.spare.pop().unwrap_or_default();
        for arg in pair.cdr.iter() {
            args.push(self.eval_in(arg, env, host)?);
        }
        match &function {
            Value::Native(native) => {
                let value = self.run_native(native, &args, env, host);
                args.clear();
                self.spare.push(args);
                Ok(Step::Done(value?))
            }
            Value::Fn(lambda) => {
                let module = self.module_to_call(lambda, host)?;
                let count = args.len();
                let scope = lambda.bind(args.drain(..), count, module);
                self.spare.push(args);
                self.body(&lambda.body, &Some(scope?), host)
            }
            other => Err(Error::new(
                ErrorKind::Type,
                format!("{other} is not a function"),
            )),
        }
    }

    /// Call `function` with values already evaluated.
    pub(crate) fn apply(
        &mut self,
        function: &Value,
        args: &[Value],
        host: &mut dyn Any,
    ) -> Result<Value> {
        match function {
            Value::Native(native) => {
                native.arity.check(&native.name, args.len())?;
                let mut call = Call { interp: self, host };
                (native.run)(&mut call, args)
            }
            Value::Fn(lambda) => {
                let module = self.module_to_call(lambda, host)?;
                let scope = Some(lambda.bind(args.iter().cloned(), args.len(), module)?);
                let mut value = Value::Nil;
                for form in lambda.body.iter() {
                    value = self.eval_in(form, &scope, host)?;
                }
                Ok(value)
            }
            other => Err(Error::new(
                ErrorKind::Type,
                format!("{other} is not a function"),
            )),
        }
    }

    /// Evaluate `forms` in order. The last one is the value, in tail
    /// position.
    fn body(&mut self, forms: &Value, env: &Env, host: &mut dyn Any) -> Result<Step> {
        let mut forms = forms.iter().peekable();
        while let Some(form) = forms.next() {
            if forms.peek().is_none() {
                return Ok(Step::Tail(form.clone(), env.clone()));
            }
            self.eval_in(form, env, host)?;
        }
        Ok(Step::Done(Value::Nil))
    }

    /// A function from `(params body...)`.
    fn lambda(&self, name: Option<Symbol>, spec: &Value, env: &Env) -> Result<Lambda> {
        let mut parts = spec.iter();
        let list = match parts.next() {
            Some(list @ (Value::Nil | Value::Pair(_))) => list,
            Some(other) => {
                return Err(Error::syntax(format!(
                    "fn: expected a list of parameters, got {other}"
                )));
            }
            None => return Err(Error::syntax("fn: expected a list of parameters")),
        };
        let parameter = |value: &Value| match value {
            Value::Symbol(name) => Ok(*name),
            other => Err(Error::syntax(format!(
                "fn: a parameter is a name, not {other}"
            ))),
        };
        let mut params = Vec::new();
        let mut rest = None;
        let mut names = list.iter();
        while let Some(value) = names.next() {
            let name = parameter(value)?;
            if name != Symbol::REST {
                params.push(name);
                continue;
            }
            match (names.next(), names.next()) {
                (Some(value), None) => rest = Some(parameter(value)?),
                _ => return Err(Error::syntax("fn: expected one name after &")),
            }
        }
        Ok(Lambda {
            name,
            params,
            rest,
            body: parts.rest().clone(),
            env: env.clone(),
            module: self.module_of(env),
            module_name: self.modules[self.module_of(env).0].name,
        })
    }

    fn special(&mut self, form: Form, args: &Value, env: &Env, host: &mut dyn Any) -> Result<Step> {
        let mut rest = args.iter();
        match form {
            // (quote x): x itself, not its value.
            Form::Quote => match (rest.next(), rest.next()) {
                (Some(value), None) => Ok(Step::Done(value.clone())),
                _ => Err(Error::syntax("quote: expected one form")),
            },

            // (if test then [else])
            Form::If => {
                let test = required(rest.next(), "if", "a test")?;
                let then = required(rest.next(), "if", "a form for when it holds")?;
                let otherwise = rest.next();
                if self.eval_in(test, env, host)?.is_truthy() {
                    Ok(Step::Tail(then.clone(), env.clone()))
                } else {
                    Ok(match otherwise {
                        Some(form) => Step::Tail(form.clone(), env.clone()),
                        None => Step::Done(Value::Nil),
                    })
                }
            }

            // (def name [value]): global at the top level, local in a body.
            Form::Def => {
                let name = name_of(rest.next(), "def")?;
                let value = match rest.next() {
                    Some(form) => self.eval_in(form, env, host)?,
                    None => Value::Nil,
                };
                // A function is known by the first name it is given.
                let value = match value {
                    Value::Fn(lambda) if lambda.name.is_none() => {
                        let mut lambda = Rc::unwrap_or_clone(lambda);
                        lambda.name = Some(name);
                        Value::Fn(Rc::new(lambda))
                    }
                    other => other,
                };
                self.define_in(env, name, value)?;
                Ok(Step::Done(Value::Symbol(name)))
            }

            // (defn name (params) body...)
            Form::Defn => {
                let name = name_of(rest.next(), "defn")?;
                let lambda = self.lambda(Some(name), rest.rest(), env)?;
                self.define_in(env, name, Value::Fn(Rc::new(lambda)))?;
                Ok(Step::Done(Value::Symbol(name)))
            }

            // (fn (params) body...), (fn (a & more) body...)
            Form::Fn => {
                let lambda = self.lambda(None, args, env)?;
                Ok(Step::Done(Value::Fn(Rc::new(lambda))))
            }

            // (let ((name value)...) body...): each value sees the names
            // before it.
            Form::Let => {
                let bindings = required(rest.next(), "let", "a list of bindings")?;
                let scope = Scope::new(env, self.module_of(env));
                let inner = Some(scope.clone());
                for binding in bindings.iter() {
                    let mut parts = binding.iter();
                    let (name, value) = match binding {
                        Value::Symbol(name) => (*name, Value::Nil),
                        Value::Pair(_) => {
                            let name = name_of(parts.next(), "let")?;
                            let value = match parts.next() {
                                Some(form) => self.eval_in(form, &inner, host)?,
                                None => Value::Nil,
                            };
                            (name, value)
                        }
                        other => {
                            return Err(Error::syntax(format!(
                                "let: expected (name value), got {other}"
                            )));
                        }
                    };
                    scope.define(name, value);
                }
                self.body(rest.rest(), &inner, host)
            }

            // (do form...)
            Form::Do => self.body(args, env, host),

            // (set! name value): change a binding that exists.
            Form::Set => {
                let name = name_of(rest.next(), "set!")?;
                let form = required(rest.next(), "set!", "a value")?;
                let value = self.eval_in(form, env, host)?;
                self.assign(env, name, value.clone())?;
                Ok(Step::Done(value))
            }

            // (and form...): the first that does not hold, else the last.
            Form::And => {
                let mut forms = rest.peekable();
                while let Some(form) = forms.next() {
                    if forms.peek().is_none() {
                        return Ok(Step::Tail(form.clone(), env.clone()));
                    }
                    let value = self.eval_in(form, env, host)?;
                    if !value.is_truthy() {
                        return Ok(Step::Done(value));
                    }
                }
                Ok(Step::Done(Value::Bool(true)))
            }

            // (or form...): the first that holds, else the last.
            Form::Or => {
                let mut forms = rest.peekable();
                while let Some(form) = forms.next() {
                    if forms.peek().is_none() {
                        return Ok(Step::Tail(form.clone(), env.clone()));
                    }
                    let value = self.eval_in(form, env, host)?;
                    if value.is_truthy() {
                        return Ok(Step::Done(value));
                    }
                }
                Ok(Step::Done(Value::Nil))
            }

            // (cond (test body...)...): the body of the first test that
            // holds, or the test's own value when it has no body.
            Form::Cond => {
                for clause in rest {
                    let mut parts = clause.iter();
                    let test = required(parts.next(), "cond", "(test body...)")?;
                    let value = self.eval_in(test, env, host)?;
                    if value.is_truthy() {
                        return match parts.rest() {
                            Value::Nil => Ok(Step::Done(value)),
                            body => self.body(body, env, host),
                        };
                    }
                }
                Ok(Step::Done(Value::Nil))
            }

            // (when test body...), (unless test body...)
            Form::When | Form::Unless => {
                let name = if form == Form::When { "when" } else { "unless" };
                let test = required(rest.next(), name, "a test")?;
                let holds = self.eval_in(test, env, host)?.is_truthy();
                if holds == (form == Form::When) {
                    self.body(rest.rest(), env, host)
                } else {
                    Ok(Step::Done(Value::Nil))
                }
            }

            // (while test body...)
            Form::While => {
                let test = required(rest.next(), "while", "a test")?;
                let body = rest.rest();
                while self.eval_in(test, env, host)?.is_truthy() {
                    // A turn with nothing to evaluate still counts.
                    self.tick()?;
                    for form in body.iter() {
                        self.eval_in(form, env, host)?;
                    }
                }
                Ok(Step::Done(Value::Nil))
            }

            // (module name options...): only first in a file, where
            // `eval_forms` takes it.
            Form::Module => Err(Error::syntax(
                "module: only the first form of a file declares a module",
            )),

            // (import name [:as alias] [:only (names...)]): another
            // module's names, as `alias/name` or as they are.
            Form::Import => {
                let name = name_of(rest.next(), "import")?;
                self.load_module(name, host)?;
                let from = self.module_named(name, "import")?;
                let here = self.module_of(env);
                let mut alias = None;
                let mut only = Vec::new();
                while let Some(option) = rest.next() {
                    let value = required(rest.next(), "import", "a value for each option")?;
                    match option {
                        Value::Keyword(option) if &*option.name() == "as" => {
                            alias = Some(name_of(Some(value), "import :as")?);
                        }
                        Value::Keyword(option) if &*option.name() == "only" => {
                            for name in value.iter() {
                                let name = name_of(Some(name), "import :only")?;
                                if from != here && !self.modules[from.0].exports.contains(&name) {
                                    return Err(Error::new(
                                        ErrorKind::Unbound,
                                        format!(
                                            "import: {} does not export {}",
                                            self.modules[from.0].name.name(),
                                            name.name()
                                        ),
                                    ));
                                }
                                only.push(name);
                            }
                        }
                        other => {
                            return Err(Error::syntax(format!(
                                "import: {other} is not an option (:as :only)"
                            )));
                        }
                    }
                }
                let module = &mut self.modules[here.0];
                if let Some(alias) = alias {
                    module.aliases.insert(alias, from);
                }
                for name in only {
                    module.imported.insert(name, (from, name));
                }
                Ok(Step::Done(Value::Symbol(name)))
            }

            // (in-module name): the forms after it at the top level, to
            // the end of what is being evaluated, are the module's, which
            // sees what the module does not export. For looking into a
            // module with :eval.
            Form::InModule => {
                let name = name_of(rest.next(), "in-module")?;
                if env.is_some() {
                    return Err(Error::syntax("in-module: only at the top level"));
                }
                self.current = self.module_named(name, "in-module")?;
                Ok(Step::Done(Value::Symbol(name)))
            }
        }
    }
}

fn required<'a>(part: Option<&'a Value>, form: &str, what: &str) -> Result<&'a Value> {
    part.ok_or_else(|| Error::syntax(format!("{form}: expected {what}")))
}

fn name_of(part: Option<&Value>, form: &str) -> Result<Symbol> {
    match part {
        Some(Value::Symbol(name)) => Ok(*name),
        Some(other) => Err(Error::syntax(format!(
            "{form}: expected a name, got {other}"
        ))),
        None => Err(Error::syntax(format!("{form}: expected a name"))),
    }
}
