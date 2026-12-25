---
tags: [reference]
text: One line of text
list: [one, two, three]
number: 42
checkbox: true
date: 2026-11-18
datetime: 2026-11-18T14:32
empty:
link: "[[Welcome]]"
---
# Markdown examples

Every piece of the syntax, to check the editor. Heading 1 above.

## Text

**Bold**, *italic*, ***both***, ~~struck~~, ==highlighted==, `code` and \*escaped\*.
A line with a comment %%hidden here%% in the middle. A plain address: https://example.com/path?q=1

### Heading 3
#### Heading 4
##### Heading 5
###### Heading 6

## Links

[[Welcome]], [[Welcome|with an alias]], [[Failover#Sequence]], [[Web servers#^pool-size]], [[#Text|in this note]], [[Does not exist]].
[Markdown link](../Runbooks/Restart%20Nginx.md), [site](https://example.com), [web-02](hostdeck://host/h-web2).

`[[Not a link]]` and `#not-a-tag`.

## Embeds

![[Web servers#^pool-size]]

![[web-traffic.svg|240]]

![Remote image](https://example.com/picture.png)

## Lists

- One
  - Two
    - Three
1. First
2. Second
   1. Inside

- [ ] To do
- [x] Done
- [/] Half

## Quotes and callouts

> A quote
> with two lines

> [!info]
> Info

> [!success] Success
> Text

> [!failure]- Closed failure
> Hidden until opened

> [!quote] Someone
> Text

## Table

| Left | Centre | Right |
| :--- | :----: | ----: |
| a    |   b    |     1 |
| **c** | `d`   |    20 |

## Code

```js
const total = items.reduce((sum, item) => sum + item.price, 0);
```

```json
{ "name": "shop", "ports": [80, 443] }
```

## Math

Inline $e^{i\pi} + 1 = 0$ and a block:

$$
\int_0^1 x^2 \, dx = \frac{1}{3}
$$

A broken formula: $\frac{1$

## Diagram

```mermaid
stateDiagram-v2
  [*] --> Draft
  Draft --> Reviewed
  Reviewed --> [*]
```

## Query

```base
filters: file.hasTag("person")
views:
  - type: table
    name: People
    order: [file.name, role, oncall]
```

## HTML

<b>Not interpreted</b> <script>alert(1)</script>

---

#reference #reference/syntax

Last line, with a footnote.[^note]

[^note]: The footnote. ^last-block
