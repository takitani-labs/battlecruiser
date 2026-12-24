# What I found

The import fails because `parse_row` **drops the last *column*** when a line ends with ~~two~~ one comma.
See [the ticket](https://example.org/issues/12 "Import") and <https://example.org/log>, or https://example.org/a_(b).
Next line  
and a hard break.\
Another one &amp; `a  b` with ``a ` tick``.

Setext title
============

Smaller
---

3. one
   - two
     continued here
lazily

     > in a quote
     > ```rust
     > let a = 1;
     >
     > ```

     | name | n |
     |:---|---:|
     | `a` | 2 |
     | b \| c |
4. next

- [ ] todo
- [x] done

* * *

    indented

	and a tab

<details>
<summary>**Not** Markdown</summary>

But **this** is.

</details>

![photo](https://example.org/image) [later][ref] and [ref] and https://a.org/a(b)).

[![badge](https://example.org/badge.svg)](https://example.org/ci)

[ref]: https://example.org/later
