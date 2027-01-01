//! From TypeScript to JavaScript, one file at a time.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AwaitExpression, BindingPattern, Class, Declaration, Decorator,
    ExportAllDeclaration, ExportFromDeclaration, Expression, ForOfStatement, Function, ImportDeclaration,
    ImportDeclarationSpecifier, ImportExpression, Program, PropertyDefinition, Statement, StringLiteral, TSTypeName,
    VariableDeclaration, VariableDeclarationKind, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType, Span};
use oxc_transformer::{EnvOptions, HelperLoaderMode, HelperLoaderOptions, TransformOptions, Transformer};

use crate::{
    Problem,
    lines::{Insertions, Lines, Places},
};

/// What the engine understands. Everything newer is written in this.
const TARGET: &str = "es2023";
/// The module with what this writes into the code, see `group.rs` in `hub-automations`.
const COMPILED: &str = "compiled";
const HOME: &str = "home";
const DEVICES: &str = "devices";
const ROOMS: &str = "rooms";
const FLOORS: &str = "floors";
/// Those with something of this home, each by its name.
const OF_THIS_HOME: [&str; 3] = [DEVICES, ROOMS, FLOORS];
/// What makes a value in the module `home`, and how many arguments it has before the options.
const MAKES: [(&str, usize); 4] = [("computed", 1), ("event", 0), ("loaded", 1), ("observable", 1)];

/// A file that can run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Compiled {
    pub code: String,
    /// The other files that it uses.
    pub imports: Vec<String>,
    /// The devices that it uses, by their names in code.
    pub devices: Vec<String>,
    /// The rooms and floors that it uses, in the same way.
    pub rooms: Vec<String>,
    pub floors: Vec<String>,
    /// What it gives to other files, except types.
    pub exports: Vec<String>,
    pub places: Places,
}

/// Makes JavaScript of a rule. `is_there` says whether there is another file with this name.
pub fn compile(code: &str, is_there: impl Fn(&str) -> bool) -> Result<Compiled, Vec<Problem>> {
    let lines = Lines::of(code);
    let problem = |at: u32, words: String| {
        let (line, column) = lines.place(at as usize);
        Problem { line: line + 1, column: column + 1, words }
    };
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, code, SourceType::ts()).parse();
    let mut problems: Vec<Problem> = parsed
        .diagnostics
        .iter()
        .map(|error| problem(error.labels.first().map_or(0, |label| label.offset()), error.message.to_string()))
        .collect();
    if !problems.is_empty() {
        return Err(problems);
    }
    let mut look = Look {
        is_there: &is_there,
        deep: 0,
        problems: Vec::new(),
        put: Insertions::default(),
        awaits: false,
        classes: Vec::new(),
        makes: BTreeMap::new(),
    };
    look.visit_program(&parsed.program);
    let Look { problems: found, mut put, awaits, classes, .. } = look;
    problems.extend(found.into_iter().map(|(at, words)| problem(at, words)));
    if !problems.is_empty() {
        return Err(problems);
    }
    let mut head = Vec::new();
    if awaits {
        head.push(format!("import{{carry as __carry}}from{COMPILED:?};"));
    }
    if !classes.is_empty() {
        head.push(format!("import{{implement as __implement}}from{COMPILED:?};"));
    }
    let mut modules: Vec<String> = Vec::new();
    for (body, kinds) in classes {
        let kinds: Vec<String> =
            kinds.into_iter().filter_map(|name| whence(&parsed.program, name, &mut modules)).collect();
        put.add(body.start + 1, format!("static{{__implement(this,()=>[{}])}}", kinds.join(",")));
    }
    head.extend(modules.iter().enumerate().map(|(number, module)| format!("import*as __m{number} from{module:?};")));
    put.add(0, head.concat());
    let edited = put.write(code);

    let parsed = Parser::new(&allocator, &edited, SourceType::ts()).parse();
    let mut program = parsed.program;
    let semantic = SemanticBuilder::new().with_enum_eval(true).with_excess_capacity(1.).build(&program);
    let edits = Lines::of(&edited);
    let of_edited = |errors: &[(Option<u32>, String)]| -> Vec<Problem> {
        errors
            .iter()
            .map(|(at, words)| problem(at.map_or(0, |at| put.before(at as usize)) as u32, words.clone()))
            .collect()
    };
    let errors: Vec<(Option<u32>, String)> = parsed
        .diagnostics
        .iter()
        .chain(semantic.diagnostics.iter())
        .map(|error| (error.labels.first().map(|label| label.offset()), error.message.to_string()))
        .collect();
    if !errors.is_empty() {
        return Err(of_edited(&errors));
    }
    let options = TransformOptions {
        env: EnvOptions::from_target(TARGET).unwrap_or_default(),
        helper_loader: HelperLoaderOptions { module_name: COMPILED.into(), mode: HelperLoaderMode::Runtime },
        ..TransformOptions::default()
    };
    let path = Path::new("rule.ts");
    let done =
        Transformer::new(&allocator, path, &options).build_with_scoping(semantic.semantic.into_scoping(), &mut program);
    let errors: Vec<_> = done
        .diagnostics
        .errors()
        .map(|error| (error.labels.first().map(|label| label.offset()), error.message.to_string()))
        .collect();
    if !errors.is_empty() {
        return Err(of_edited(&errors));
    }
    let Uses { files, home: [devices, rooms, floors] } = uses(&program);
    let exports = exports(&program);
    let all = |names: BTreeSet<String>| names.into_iter().collect::<Vec<_>>();
    let made = Codegen::new()
        .with_options(CodegenOptions { source_map_path: Some(path.into()), ..CodegenOptions::default() })
        .build(&program);
    let tokens = made.map.iter().flat_map(|map| map.get_tokens());
    let places = tokens.map(|token| {
        let written = put.before(edits.offset(token.get_src_line(), token.get_src_col()));
        let (line, column) = lines.place(written);
        [token.get_dst_line(), token.get_dst_col(), line, column]
    });
    let mut places: Vec<[u32; 4]> = places.collect();
    places.sort_unstable();
    Ok(Compiled {
        code: made.code,
        imports: all(files),
        devices: all(devices),
        rooms: all(rooms),
        floors: all(floors),
        exports: all(exports),
        places: Places(places),
    })
}

/// Looks for what can't work in a rule, and for where something has to be put in.
struct Look<'a, 'b> {
    is_there: &'b dyn Fn(&str) -> bool,
    /// How many functions this is in.
    deep: usize,
    problems: Vec<(u32, String)>,
    put: Insertions,
    awaits: bool,
    /// Classes that are more than what they extend: where their bodies are, and what they implement.
    classes: Vec<(Span, Vec<&'a str>)>,
    /// Those of [`MAKES`] that this file uses, by what it calls them.
    makes: BTreeMap<String, usize>,
}

impl Look<'_, '_> {
    /// Gives a value without a label the name that it has in the code, so that people can read what a rule looks at.
    fn name(&mut self, name: &str, value: &Expression<'_>) {
        let Expression::CallExpression(call) = value.get_inner_expression() else { return };
        let Expression::Identifier(maker) = &call.callee else { return };
        let Some(&before) = self.makes.get(maker.name.as_str()) else { return };
        if call.arguments.len() != before || call.arguments.iter().any(Argument::is_spread) {
            return;
        }
        let options = format!("{{ label: {:?} }}", words(name));
        match call.arguments.last() {
            Some(last) => self.put.add(last.span().end, format!(", {options}")),
            None => self.put.add(call.span.end - 1, options),
        }
    }

    fn problem(&mut self, span: Span, words: impl Into<String>) {
        self.problems.push((span.start, words.into()));
    }

    fn source(&mut self, span: Span, name: &str) {
        match name.strip_prefix("./") {
            None if name == HOME || OF_THIS_HOME.contains(&name) => {}
            None => self.problem(
                span,
                format!(
                    "There is no “{name}”. A rule can use \"home\", \"devices\", \"rooms\", \"floors\" and other files, \
                     such as \"./guests\"."
                ),
            ),
            Some(file) if (self.is_there)(file) => {}
            Some(file) => match file.rsplit_once('.') {
                Some((name, _)) if (self.is_there)(name) => {
                    self.problem(span, format!("Write \"./{name}\" without what comes after the dot."))
                }
                _ => self.problem(span, format!("There is no file with the name “{file}”.")),
            },
        }
    }

    fn waits(&mut self, span: Span) {
        if self.deep == 0 {
            self.problem(span, "A file can't wait for something outside of a function. Use whenever or once for that.");
        }
    }
}

impl<'a> Visit<'a> for Look<'a, '_> {
    fn visit_function(&mut self, it: &Function<'a>, flags: oxc_semantic::ScopeFlags) {
        self.deep += 1;
        walk::walk_function(self, it, flags);
        self.deep -= 1;
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.deep += 1;
        walk::walk_arrow_function_expression(self, it);
        self.deep -= 1;
    }

    fn visit_await_expression(&mut self, it: &AwaitExpression<'a>) {
        self.waits(it.span);
        let what = it.argument.span();
        self.put.add(what.start, "__carry(");
        walk::walk_await_expression(self, it);
        self.put.add(what.end, ")");
        self.awaits = true;
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        if it.r#await {
            self.problem(
                it.span,
                "“for await” doesn't work in a rule. Use whenever for something that happens again and again.",
            );
        }
        walk::walk_for_of_statement(self, it);
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        if it.kind == VariableDeclarationKind::AwaitUsing {
            self.problem(it.span, "“await using” doesn't work in a rule. Use “using” instead.");
        }
        walk::walk_variable_declaration(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        walk::walk_variable_declarator(self, it);
        if let (BindingPattern::BindingIdentifier(name), Some(value)) = (&it.id, &it.init) {
            self.name(&name.name, value);
        }
    }

    fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
        walk::walk_property_definition(self, it);
        let name = it.key.name().and_then(|name| name.into_cow_str());
        if let (Some(name), Some(value)) = (name, &it.value) {
            self.name(&name, value);
        }
    }

    fn visit_decorator(&mut self, it: &Decorator<'a>) {
        self.problem(it.span, "Decorators don't work in a rule.");
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        self.problem(it.span, "Write imports at the beginning of the file.");
        walk::walk_import_expression(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        self.source(it.source.span, &text(&it.source));
        for specifier in it.specifiers.iter().flatten() {
            match specifier {
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(all)
                    if OF_THIS_HOME.contains(&&*text(&it.source)) =>
                {
                    self.problem(
                        all.span,
                        "Import each one by its name, such as import { sofaLamp } from \"devices\".",
                    );
                }
                ImportDeclarationSpecifier::ImportSpecifier(one) if one.local.name.starts_with("__") => {
                    self.problem(one.span, "Names that begin with two underscores are for the hub.");
                }
                ImportDeclarationSpecifier::ImportSpecifier(one) if it.source.value == HOME => {
                    let made = MAKES.iter().find(|(name, _)| one.imported.name() == *name);
                    self.makes.extend(made.map(|(_, before)| (one.local.name.to_string(), *before)));
                }
                _ => {}
            }
        }
    }

    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        self.source(it.source.span, &text(&it.source));
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        self.source(it.source.span, &text(&it.source));
        if OF_THIS_HOME.contains(&&*text(&it.source)) {
            self.problem(it.span, "Export each one by its name.");
        }
    }

    fn visit_class(&mut self, it: &Class<'a>) {
        let names = it.implements.iter().filter_map(|one| match &one.expression {
            TSTypeName::IdentifierReference(name) => Some(name.name.as_str()),
            _ => None,
        });
        let names: Vec<&str> = names.collect();
        if !names.is_empty() {
            self.classes.push((it.body.span, names));
        }
        walk::walk_class(self, it);
    }
}

/// Something with half of a letter in it is the name of nothing.
fn text(it: &StringLiteral<'_>) -> String {
    it.value.as_str().unwrap_or_default().to_owned()
}

/// What people read instead of a name in code, as `wordsOf` in `packages/home/src/words.ts` does it.
fn words(name: &str) -> String {
    let mut words = String::with_capacity(name.len() + 8);
    let mut before = None;
    for letter in name.trim_start_matches(['_', '#', '$']).chars() {
        if letter.is_uppercase() && before.is_some_and(|before: char| before.is_lowercase() || before.is_numeric()) {
            words.push(' ');
        }
        match letter {
            '_' => words.push(' '),
            _ if words.is_empty() => words.extend(letter.to_uppercase()),
            _ => words.extend(letter.to_lowercase()),
        }
        before = Some(letter);
    }
    words
}

/// How code gets at something that a class implements. `None` if that is only an interface in this file.
///
/// Others may be interfaces, too, and importing one of those would fail. Something that isn't in a whole module is just not
/// there.
fn whence(program: &Program<'_>, name: &str, modules: &mut Vec<String>) -> Option<String> {
    for statement in &program.body {
        let class = match statement {
            Statement::ImportDeclaration(import) => {
                let imported = import.specifiers.iter().flatten().find_map(|specifier| match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(one) if one.local.name == name => {
                        Some(one.imported.name().to_string())
                    }
                    _ => None,
                });
                let Some(imported) = imported else { continue };
                let source = text(&import.source);
                let number = modules.iter().position(|known| *known == source).unwrap_or_else(|| {
                    modules.push(source);
                    modules.len() - 1
                });
                return Some(format!("__m{number}.{imported}"));
            }
            Statement::ClassDeclaration(class) => Some(&**class),
            Statement::ExportDeclaration(export) => match &export.declaration {
                Declaration::ClassDeclaration(class) => Some(&**class),
                _ => None,
            },
            _ => None,
        };
        if class.and_then(|class| class.id.as_ref()).is_some_and(|id| id.name == name) {
            return Some(name.to_owned());
        }
    }
    None
}

/// What is still used when all types are gone.
#[derive(Default)]
struct Uses {
    files: BTreeSet<String>,
    /// For each of [`OF_THIS_HOME`], the names in code.
    home: [BTreeSet<String>; 3],
}

fn uses(program: &Program<'_>) -> Uses {
    let mut uses = Uses::default();
    for statement in &program.body {
        let (source, names): (String, Vec<String>) = match statement {
            Statement::ImportDeclaration(it) => {
                let names = it.specifiers.iter().flatten().filter_map(|specifier| match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(one) => Some(one.imported.name().to_string()),
                    _ => None,
                });
                (text(&it.source), names.collect())
            }
            Statement::ExportFromDeclaration(it) => {
                (text(&it.source), it.specifiers.iter().map(|one| one.local.name().to_string()).collect())
            }
            Statement::ExportAllDeclaration(it) => (text(&it.source), Vec::new()),
            _ => continue,
        };
        match source.strip_prefix("./") {
            Some(file) => drop(uses.files.insert(file.to_owned())),
            None => {
                if let Some(index) = OF_THIS_HOME.iter().position(|module| *module == source) {
                    uses.home[index].extend(names);
                }
            }
        }
    }
    uses
}

/// The names under which others can import something. What is passed on with a star isn't among them.
fn exports(program: &Program<'_>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for statement in &program.body {
        match statement {
            Statement::ExportDeclaration(it) => match &it.declaration {
                Declaration::VariableDeclaration(all) => {
                    let made = all.declarations.iter().flat_map(|one| one.id.get_binding_identifiers());
                    names.extend(made.map(|name| name.name.to_string()));
                }
                Declaration::FunctionDeclaration(it) => names.extend(it.id.iter().map(|name| name.name.to_string())),
                Declaration::ClassDeclaration(it) => names.extend(it.id.iter().map(|name| name.name.to_string())),
                _ => {}
            },
            Statement::ExportNamedDeclaration(it) => {
                names.extend(it.specifiers.iter().map(|one| one.exported.name().to_string()));
            }
            Statement::ExportFromDeclaration(it) => {
                names.extend(it.specifiers.iter().map(|one| one.exported.name().to_string()));
            }
            _ => {}
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(code: &str) -> Compiled {
        compile(code, |name| name == "guests").unwrap_or_else(|problems| panic!("{problems:?}"))
    }

    fn wrong(code: &str) -> Vec<(u32, u32, String)> {
        let problems = compile(code, |name| name == "guests").expect_err("something is wrong with it");
        problems.into_iter().map(|Problem { line, column, words }| (line, column, words)).collect()
    }

    #[test]
    fn types_go_and_places_stay() {
        let code = "import { keep, type Light } from \"home\";\nimport { sofaLamp, unused } from \"devices\";\n\
                    import type { Guest } from \"./guests\";\n\ninterface Lamp { light: Light }\n\n\
                    const lamp: Lamp = { light: sofaLamp };\nkeep(lamp.light.isOn, (): boolean => true);\n";
        let made = made(code);
        assert_eq!((made.imports, made.devices), (vec![], vec!["sofaLamp".to_owned()]));
        assert!(!made.code.contains("interface") && !made.code.contains("unused"), "{}", made.code);
        let line = made.code.lines().position(|line| line.starts_with("keep(")).unwrap() as u32 + 1;
        assert_eq!(made.places.written(line, 6), Some((8, 6)));
    }

    #[test]
    fn rooms_and_floors_are_used_like_devices() {
        let made = made(
            "import { bedroom, type attic } from \"rooms\";\nimport { upstairs } from \"floors\";\n\
             console.log(bedroom.name, upstairs.name);",
        );
        assert_eq!((made.devices, made.rooms, made.floors), (vec![], vec!["bedroom".into()], vec!["upstairs".into()]));
        assert_eq!(wrong("import * as all from \"rooms\";\nconsole.log(all);")[0].0, 1);
    }

    #[test]
    fn code_after_an_await_knows_where_it_belongs() {
        let code = "import { once } from \"home\";\nonce(() => true, async () => {\n  const a = await first(await second());\n  throw a;\n});";
        let made = made(code);
        assert!(made.code.starts_with("import { carry as __carry } from \"compiled\";"), "{}", made.code);
        assert!(made.code.contains("await __carry(first(await __carry(second())))"), "{}", made.code);
        let line = made.code.lines().position(|line| line.contains("throw a")).unwrap() as u32 + 1;
        assert_eq!(made.places.written(line, 2), Some((4, 3)));
    }

    #[test]
    fn a_value_has_its_name_from_the_code() {
        let made = made(
            "import { computed, event, observable as value, observable, time } from \"home\";\n\
             const isLate = computed(() => time.isBetween(\"22:00\", \"06:00\"));\n\
             export const guests = value(false), named = observable(1, { label: \"Mine\" }), none = observable<number>();\n\
             const rang = event<void>();\n\
             class Hall { readonly #isWarm = computed(() => isLate(),); size = loaded(1); }\n\
             function loaded(is: number) { const inside = is; return inside; }\n\
             console.log(rang, none, Hall);",
        );
        let labels: Vec<&str> =
            made.code.split("label: \"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
        assert_eq!(labels, ["Is late", "Guests", "Mine", "Rang", "Is warm"], "{}", made.code);
    }

    #[test]
    fn a_class_remembers_what_it_implements() {
        let code = "import { Thermostat, PowerMeter as Meter, type State } from \"home\";\n\
                    export class Pump extends Thermostat implements Meter, Local, Shape { constructor(private readonly of: State<number>) { super(\"Pump\"); } }\n\
                    class Local {}\ninterface Shape {}";
        let made = made(code);
        assert!(made.code.contains("__implement(this, () => [__m0.PowerMeter, Local])"), "{}", made.code);
        assert!(made.code.contains("this.of = of"), "{}", made.code);
    }

    #[test]
    fn using_works_in_older_engines() {
        let made = made("import { scope } from \"home\";\nexport function f() {\n  using all = scope(() => {});\n}");
        assert!(made.code.contains("compiled/helpers/usingCtx"), "{}", made.code);
    }

    #[test]
    fn mistakes_say_where_they_are() {
        assert_eq!(wrong("const a = ;")[0].0, 1);
        let [(line, column, words)] = &wrong("\n import fs from \"fs\";")[..] else { panic!("one is enough") };
        assert_eq!((*line, *column), (2, 17));
        assert!(words.contains("“fs”"));
        assert!(wrong("import { a } from \"./nobody\";")[0].2.contains("no file with the name “nobody”"));
        assert!(wrong("import { a } from \"./guests.ts\";")[0].2.contains("\"./guests\""));
        assert!(wrong("await fetch(\"x\");")[0].2.contains("outside of a function"));
        assert!(wrong("import * as all from \"devices\"; all.x;")[0].2.contains("by its name"));
        assert!(wrong("const it = await import(\"home\");").len() == 2);
        assert!(wrong("async function f() { for await (const a of b) {} }")[0].2.contains("whenever"));
        assert!(wrong("let a = 1; let a = 2;")[0].0 == 1);
    }

    #[test]
    fn files_that_are_used_are_known() {
        let made =
            made("import { guests } from \"./guests\";\nexport { lamp } from \"devices\";\nconsole.log(guests);");
        assert_eq!((made.imports, made.devices), (vec!["guests".to_owned()], vec!["lamp".to_owned()]));
        assert_eq!(made.exports, ["lamp"]);
    }
}
