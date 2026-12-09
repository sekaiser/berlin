//! Audit the selected Tera template closure for escape bypasses.
//! Tera treats `safe` specially, bypassing registered filters.
use std::collections::BTreeSet;
use tera::{Tera, ast::*};

pub(super) fn audit(tera: &Tera, root_name: &str) -> Result<(), String> {
    Audit {
        tera,
        seen: BTreeSet::new(),
    }
    .template(root_name)
}

struct Audit<'a> {
    tera: &'a Tera,
    seen: BTreeSet<String>,
}

impl Audit<'_> {
    fn template(&mut self, name: &str) -> Result<(), String> {
        if !self.seen.insert(name.into()) {
            return Ok(());
        }
        let template = self
            .tera
            .templates
            .get(name)
            .ok_or_else(|| format!("missing template '{name}'"))?;
        self.nodes(&template.ast)
    }

    fn nodes(&mut self, nodes: &[Node]) -> Result<(), String> {
        nodes.iter().try_for_each(|node| self.node(node))
    }

    fn node(&mut self, node: &Node) -> Result<(), String> {
        match node {
            Node::VariableBlock(_, expr) => reject(expression(expr)),
            Node::Set(_, set) => reject(expression(&set.value)),
            Node::MacroDefinition(_, m, _) => {
                self.guarded_nodes(m.args.values().flatten().any(expression), &m.body)
            }
            Node::FilterSection(_, f, _) => self.guarded_nodes(filter(&f.filter), &f.body),
            Node::Block(_, b, _) => self.nodes(&b.body),
            Node::Forloop(_, f, _) => self.for_loop(f),
            Node::If(i, _) => self.conditional(i),
            _ => self.dependency(node),
        }
    }

    fn guarded_nodes(&mut self, unsafe_filter: bool, body: &[Node]) -> Result<(), String> {
        reject(unsafe_filter)?;
        self.nodes(body)
    }

    fn dependency(&mut self, node: &Node) -> Result<(), String> {
        match node {
            Node::Extends(_, name) | Node::ImportMacro(_, name, _) => self.template(name),
            Node::Include(_, names, ignore_missing) => self.includes(names, *ignore_missing),
            _ => Ok(()),
        }
    }

    fn includes(&mut self, names: &[String], ignore_missing: bool) -> Result<(), String> {
        for name in names {
            if self.tera.templates.contains_key(name) || !ignore_missing {
                self.template(name)?;
            }
        }
        Ok(())
    }

    fn for_loop(&mut self, node: &Forloop) -> Result<(), String> {
        reject(expression(&node.container))?;
        self.nodes(&node.body)?;
        node.empty_body
            .as_deref()
            .map_or(Ok(()), |body| self.nodes(body))
    }

    fn conditional(&mut self, node: &If) -> Result<(), String> {
        for (_, condition, body) in &node.conditions {
            reject(expression(condition))?;
            self.nodes(body)?;
        }
        node.otherwise
            .as_ref()
            .map_or(Ok(()), |(_, body)| self.nodes(body))
    }
}

fn reject(unsafe_filter: bool) -> Result<(), String> {
    if unsafe_filter {
        Err("safe is forbidden in publication templates; use renderer-owned slots".into())
    } else {
        Ok(())
    }
}

fn filter(filter: &FunctionCall) -> bool {
    filter.name == "safe" || filter.args.values().any(expression)
}

fn expression(expr: &Expr) -> bool {
    expr.filters.iter().any(filter) || value(&expr.val)
}

fn binary(lhs: &Expr, rhs: &Expr) -> bool {
    expression(lhs) || expression(rhs)
}

fn value(expr_value: &ExprVal) -> bool {
    match expr_value {
        ExprVal::Math(e) => binary(&e.lhs, &e.rhs),
        ExprVal::Logic(e) => binary(&e.lhs, &e.rhs),
        ExprVal::In(e) => binary(&e.lhs, &e.rhs),
        _ => nested_value(expr_value),
    }
}

fn nested_value(expr_value: &ExprVal) -> bool {
    match expr_value {
        ExprVal::Array(v) => v.iter().any(expression),
        ExprVal::FunctionCall(f) => f.args.values().any(expression),
        ExprVal::MacroCall(f) => f.args.values().any(expression),
        ExprVal::Test(t) => t.args.iter().any(expression),
        ExprVal::StringConcat(c) => c.values.iter().any(value),
        _ => false,
    }
}
