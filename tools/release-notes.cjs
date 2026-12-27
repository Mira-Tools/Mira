const fs = require('node:fs');
const path = require('node:path');

const languages = { en: 'English', zh: '简体中文', fr: 'Français', ru: 'Русский' };

function historyOf(language) {
  return fs.readFileSync(path.join(__dirname, '../docs/updates', language + '.md'), 'utf8');
}

// The history is newest first. Compare versions and component ranges across translations
// so that a release cannot silently include a stale translation or a different upgrade path.
function readHistory(tag, language, text) {
  const sections = text.replace(/\r\n/g, '\n').split(/^## (?=v\d)/m).slice(1);
  const versions = sections.map(section => section.split('\n', 1)[0].trim());
  if (versions.length !== 5 || versions[0] !== tag) {
    throw Error(`docs/updates/${language}.md must contain the latest five versions, starting with ${tag}`);
  }
  const signature = sections.map((section, index) => {
    const version = versions[index];
    if (!/^v\d+\.\d+\.\d+$/.test(version) || (index && versions[index - 1].localeCompare(version, 'en', { numeric: true }) <= 0)) {
      throw Error(`Expected newest first in ${language}.md at ${version}`);
    }
    const [manager, ...components] = section.split(/^<details>$/m);
    const count = body => (body.match(/^- \*\*[^*]+\*\* .+$/gm) || []).length;
    if (!count(manager)) throw Error(`Missing Mira notes for ${version} in ${language}.md`);
    const ranges = components.map(body => {
      const match = /^<summary>.+(?:：| · )(\S+)(?: 更新至 | → )(\S+)<\/summary>$/m.exec(body);
      if (!match || !count(body) || !body.trimEnd().endsWith('</details>')) {
        throw Error(`Invalid component notes for ${version} in ${language}.md`);
      }
      return [match[1], match[2], count(body)];
    });
    return [version, count(manager), ranges];
  });
  return { current: sections[0].slice(tag.length).trim(), signature: JSON.stringify(signature) };
}

function releaseNotes(tag, read = historyOf) {
  const notes = {};
  const links = [];
  for (const [language, label] of Object.entries(languages)) {
    const history = readHistory(tag, language, read(language));
    if (notes.en && notes.en.signature !== history.signature) {
      throw Error(`The versions, components or change counts in ${language}.md differ from en.md`);
    }
    notes[language] = history;
    const url = `https://github.com/Mira-Tools/Mira/blob/${tag}/docs/updates/${language}.md#${tag.replaceAll('.', '')}`;
    links.push(`[${label}](${url})`);
  }
  return [`## ${tag}`, notes.en.current, '---', notes.zh.current, links.join(' · ')].join('\n\n') + '\n';
}

if (require.main === module) {
  const [tag, output] = process.argv.slice(2);
  fs.writeFileSync(output, releaseNotes(tag));
}

module.exports = { releaseNotes };
